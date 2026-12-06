// Infinite draggable 2D architecture canvas with a hierarchical folder tree.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::epaint::CubicBezierShape;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num, fmt_zoom};
use crate::modules::fs_scanner::FileEntry;
use crate::modules::storage::Language;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// Canvas tile size in canvas units at 100% zoom.
const TILE_SIZE: Vec2 = Vec2::new(236.0, 108.0);
/// Desktop corner radius of file tiles.
const TILE_RADIUS: u8 = 10;
/// Folder node size in canvas units at 100% zoom.
const FOLDER_SIZE: Vec2 = Vec2::new(210.0, 64.0);
/// Folder node corner radius.
const FOLDER_RADIUS: u8 = palette::RADIUS_CARD;
/// Horizontal distance between tree depth columns.
const TREE_COL_STEP: f32 = 310.0;
/// Vertical distance between tree rows.
const TREE_ROW_STEP: f32 = 124.0;
/// Top-left origin of an auto-arranged tree.
const TREE_ORIGIN: Vec2 = Vec2::new(40.0, 32.0);
/// Radius of a connection port.
const PORT_RADIUS: f32 = 3.5;
/// Spacing between auto-placed columns.
const GRID_STEP: Vec2 = Vec2::new(262.0, 140.0);
/// Auto-placement columns before a new row starts.
const AUTO_COLUMNS: usize = 5;
/// Spacing of the dotted background in canvas units.
const DOT_SPACING: f32 = 32.0;
/// Minimum zoom factor.
const MIN_ZOOM: f32 = 0.35;
/// Maximum zoom factor.
const MAX_ZOOM: f32 = 2.5;
/// Multiplicative step used by the toolbar zoom buttons.
const ZOOM_STEP: f32 = 1.2;
/// Toolbar button widths: zoom out, zoom readout, zoom in, "Reset", "Tree Layout", "Links", "+ File", "+ Block".
const TOOLBAR_WIDTHS: [f32; 8] = [40.0, 64.0, 40.0, 64.0, 100.0, 64.0, 72.0, 78.0];
/// Toolbar pill height.
const TOOLBAR_HEIGHT: f32 = 36.0;
/// Gap between toolbar controls.
const TOOLBAR_GAP: f32 = 4.0;
/// Inner padding of the toolbar pill.
const TOOLBAR_PAD: f32 = 6.0;
/// Distance between the toolbar and the bottom edge of the canvas.
const TOOLBAR_BOTTOM: f32 = 20.0;
/// Floating HUD width.
const HUD_WIDTH: f32 = 470.0;
/// Floating HUD height.
const HUD_HEIGHT: f32 = 40.0;
/// Distance between the HUD and the top-right corner.
const HUD_MARGIN: f32 = 18.0;
/// Group block corner radius.
const BLOCK_RADIUS: u8 = palette::RADIUS_CARD;
/// Group block header height in canvas units.
const BLOCK_HEADER: f32 = 32.0;
/// Minimum group block size in canvas units.
const BLOCK_MIN: Vec2 = Vec2::new(180.0, 130.0);
/// Group block fill alpha.
const BLOCK_FILL_ALPHA: u8 = 170;
/// Soft drop shadow under every tile.
const TILE_SHADOW: egui::Shadow = egui::Shadow {
    offset: [0, 6],
    blur: 18,
    spread: 0,
    color: Color32::from_black_alpha(110),
};

/// Linear color interpolation used by the glow transitions.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

/// Damped glow value and velocity of one canvas node.
#[derive(Clone, Copy, Default)]
struct Glow {
    value: f32,
    velocity: f32,
}

/// Drives every tracked glow with a 280 Hz critically damped spring.
fn animate_glow_map(map: &mut BTreeMap<String, Glow>, active: &[String], dt: f32) -> bool {
    for key in active {
        map.entry(key.clone()).or_default();
    }

    let mut moving = false;
    map.retain(|key, glow| {
        let target = if active.iter().any(|item| item == key) {
            1.0
        } else {
            0.0
        };
        animations::spring_step(
            &mut glow.value,
            &mut glow.velocity,
            target,
            animations::STIFFNESS,
            dt,
        );
        if (glow.value - target).abs() > 0.002 || glow.velocity.abs() > 0.01 {
            moving = true;
        }
        target > 0.0 || glow.value > 0.004
    });
    moving
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LayoutFile {
    #[serde(default)]
    positions: BTreeMap<String, [f32; 2]>,
    #[serde(default)]
    folders: BTreeMap<String, [f32; 2]>,
    #[serde(default)]
    blocks: Vec<Block>,
    #[serde(default)]
    collapsed: Vec<String>,
}

/// Persisted, draggable architecture group block.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub id: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One directory of the derived project tree.
struct DirNode {
    name: String,
    depth: usize,
    parent: Option<String>,
    folders: Vec<String>,
    files: Vec<String>,
    child_count: usize,
}

/// Derived project directory tree plus a stable pre-order list of folders.
struct DirTree {
    nodes: BTreeMap<String, DirNode>,
    order: Vec<String>,
}

impl DirTree {
    fn build(files: &[FileEntry], root_label: String) -> Self {
        let mut nodes: BTreeMap<String, DirNode> = BTreeMap::new();
        nodes.insert(
            String::new(),
            DirNode {
                name: root_label,
                depth: 0,
                parent: None,
                folders: Vec::new(),
                files: Vec::new(),
                child_count: 0,
            },
        );

        for file in files {
            let segments: Vec<&str> = file
                .rel
                .split('/')
                .filter(|segment| !segment.is_empty())
                .collect();
            if segments.is_empty() {
                continue;
            }

            let mut parent = String::new();
            for (index, segment) in segments.iter().enumerate() {
                if index + 1 == segments.len() {
                    if let Some(node) = nodes.get_mut(&parent) {
                        if !node.files.contains(&file.rel) {
                            node.files.push(file.rel.clone());
                        }
                    }
                } else {
                    let id = if parent.is_empty() {
                        (*segment).to_string()
                    } else {
                        format!("{parent}/{segment}")
                    };
                    if !nodes.contains_key(&id) {
                        nodes.insert(
                            id.clone(),
                            DirNode {
                                name: (*segment).to_string(),
                                depth: index + 1,
                                parent: Some(parent.clone()),
                                folders: Vec::new(),
                                files: Vec::new(),
                                child_count: 0,
                            },
                        );
                        if let Some(node) = nodes.get_mut(&parent) {
                            if !node.folders.contains(&id) {
                                node.folders.push(id.clone());
                            }
                        }
                    }
                    parent = id;
                }
            }
        }

        for node in nodes.values_mut() {
            node.folders.sort();
            node.files.sort();
            node.child_count = node.folders.len() + node.files.len();
        }

        let mut order = Vec::with_capacity(nodes.len());
        let mut stack = vec![String::new()];
        while let Some(id) = stack.pop() {
            let Some(node) = nodes.get(&id) else {
                continue;
            };
            order.push(id.clone());
            for child in node.folders.iter().rev() {
                stack.push(child.clone());
            }
        }

        Self { nodes, order }
    }
}

/// What one frame of canvas interaction asks the app to do.
#[derive(Default)]
pub struct CanvasOutcome {
    /// File opened by double-click.
    pub open: Option<std::path::PathBuf>,
    /// Relative path of a file to create on disk.
    pub create_file: Option<String>,
    /// Whether the created file receives a minimal starter snippet.
    pub create_starter: bool,
    /// Old and new relative path of a file to rename on disk.
    pub rename_file: Option<(String, String)>,
}

/// Item selected for renaming.
enum RenameTarget {
    Block(usize),
    File(String),
}

/// Inline rename modal state.
struct RenameState {
    target: RenameTarget,
    buffer: String,
}

/// Persistent canvas state.
pub struct CanvasState {
    pub pan: Vec2,
    pub zoom: f32,
    pub positions: BTreeMap<String, Pos2>,
    pub blocks: Vec<Block>,
    pub loaded_root: Option<PathBuf>,
    pub dirty: bool,
    /// Last root seen by `load`, used when `loaded_root` was not set.
    last_root: Option<PathBuf>,
    /// Damped motion targets.
    target_pan: Vec2,
    target_zoom: f32,
    /// Tile highlighted by the last single click.
    selected: Option<String>,
    /// Block currently being dragged.
    drag_block: Option<usize>,
    /// File tiles carried by the dragged block.
    drag_members: Vec<String>,
    /// Rename modal state.
    rename: Option<RenameState>,
    /// "+ File" modal buffer.
    file_new: Option<String>,
    /// Whether the "+ File" modal writes a starter snippet.
    file_new_starter: bool,
    /// Monotonic block id counter.
    block_seq: u32,
    /// Positions of folder nodes, keyed by relative directory path ("" is the root).
    folder_positions: BTreeMap<String, Pos2>,
    /// Folders collapsed by the user.
    collapsed: BTreeSet<String>,
    /// Smooth collapse/expand animation values per folder.
    collapse_anim: BTreeMap<String, f32>,
    /// Derived directory tree.
    tree: Option<DirTree>,
    /// Signature of the file list that produced `tree`.
    tree_sig: Option<u64>,
    /// Map from relative file path to index in the scanned file list.
    file_index: HashMap<String, usize>,
    /// Visibility factor per folder, including collapse animation.
    node_vis: BTreeMap<String, f32>,
    /// Whether a folder or one of its descendants matches the filter.
    folder_match: BTreeMap<String, bool>,
    /// Inline HUD filter text.
    filter: String,
    /// Whether dependency links are drawn.
    links_on: bool,
    /// Resolved dependency edges.
    links: Vec<(String, String)>,
    /// Background dependency scan receiver.
    links_rx: Option<Receiver<Vec<(String, String)>>>,
    /// Signature the current link scan belongs to.
    links_sig: Option<u64>,
    /// Whether a dependency scan is in flight.
    links_scanning: bool,
    /// Node currently hovered or dragged, used to glow connections.
    hovered_folder: Option<String>,
    dragged_folder: Option<String>,
    hovered_file: Option<String>,
    dragged_file: Option<String>,
    /// 280 Hz hover glow per folder node.
    folder_glow: BTreeMap<String, Glow>,
    /// 280 Hz hover glow per file tile.
    file_glow: BTreeMap<String, Glow>,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            positions: BTreeMap::new(),
            blocks: Vec::new(),
            loaded_root: None,
            dirty: false,
            last_root: None,
            target_pan: Vec2::ZERO,
            target_zoom: 1.0,
            selected: None,
            drag_block: None,
            drag_members: Vec::new(),
            rename: None,
            file_new: None,
            file_new_starter: false,
            block_seq: 0,
            folder_positions: BTreeMap::new(),
            collapsed: BTreeSet::new(),
            collapse_anim: BTreeMap::new(),
            tree: None,
            tree_sig: None,
            file_index: HashMap::new(),
            node_vis: BTreeMap::new(),
            folder_match: BTreeMap::new(),
            filter: String::new(),
            links_on: false,
            links: Vec::new(),
            links_rx: None,
            links_sig: None,
            links_scanning: false,
            hovered_folder: None,
            dragged_folder: None,
            hovered_file: None,
            dragged_file: None,
            folder_glow: BTreeMap::new(),
            file_glow: BTreeMap::new(),
        }
    }
}

impl CanvasState {
    /// Loads persisted tile coordinates, folder coordinates, collapse state and group blocks.
    pub fn load(&mut self, root: &Path) {
        self.positions.clear();
        self.blocks.clear();
        self.folder_positions.clear();
        self.collapsed.clear();
        self.collapse_anim.clear();
        self.tree = None;
        self.tree_sig = None;
        self.file_index.clear();
        self.node_vis.clear();
        self.folder_match.clear();
        self.folder_glow.clear();
        self.file_glow.clear();
        self.links.clear();
        self.links_rx = None;
        self.links_sig = None;
        self.links_scanning = false;
        self.pan = Vec2::ZERO;
        self.zoom = 1.0;
        self.target_pan = Vec2::ZERO;
        self.target_zoom = 1.0;
        self.loaded_root = Some(root.to_path_buf());
        self.last_root = Some(root.to_path_buf());
        self.dirty = false;

        let path = root.join(".nodcode").join("layout.json");
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(layout) = serde_json::from_str::<LayoutFile>(&raw) else {
            return;
        };
        for (rel, [x, y]) in layout.positions {
            self.positions.insert(rel, Pos2::new(x, y));
        }
        for (rel, [x, y]) in layout.folders {
            self.folder_positions.insert(rel, Pos2::new(x, y));
        }
        self.collapsed = layout.collapsed.into_iter().collect();
        self.block_seq = layout.blocks.len() as u32;
        self.blocks = layout.blocks;
    }

    /// Saves tile coordinates, folder coordinates, collapse state and group blocks.
    pub fn save(&self, root: &Path) {
        let mut positions = BTreeMap::new();
        for (rel, pos) in &self.positions {
            positions.insert(rel.clone(), [pos.x, pos.y]);
        }
        let mut folders = BTreeMap::new();
        for (rel, pos) in &self.folder_positions {
            folders.insert(rel.clone(), [pos.x, pos.y]);
        }
        let layout = LayoutFile {
            positions,
            folders,
            blocks: self.blocks.clone(),
            collapsed: self.collapsed.iter().cloned().collect(),
        };
        let Ok(json) = serde_json::to_string_pretty(&layout) else {
            return;
        };
        let dir = root.join(".nodcode");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = std::fs::write(dir.join("layout.json"), json);
    }

    /// Adds and removes tiles to match the scanned files and keeps the tree in sync.
    pub fn sync(&mut self, files: &[FileEntry]) {
        let existing: HashSet<&str> = files.iter().map(|file| file.rel.as_str()).collect();

        let before = self.positions.len();
        self.positions
            .retain(|rel, _| existing.contains(rel.as_str()));
        if self.positions.len() != before {
            self.dirty = true;
        }

        let unpositioned = self.positions.is_empty() && self.folder_positions.is_empty();

        for file in files {
            if self.positions.contains_key(&file.rel) {
                continue;
            }
            let index = self.positions.len();
            let position = self.free_slot(index);
            self.positions.insert(file.rel.clone(), position);
            self.dirty = true;
        }

        let rebuilt = self.ensure_tree(files);
        if unpositioned && !files.is_empty() {
            self.tree_layout(files);
        } else if rebuilt {
            let tree = self.tree.take();
            if let Some(tree) = tree.as_ref() {
                self.ensure_folder_positions(tree);
            }
            self.tree = tree;
        }
    }

    /// Finds a grid slot that does not overlap an existing tile.
    fn free_slot(&self, start: usize) -> Pos2 {
        let limit = start + self.positions.len() + 4096;
        let mut index = start;
        loop {
            let column = index % AUTO_COLUMNS;
            let row = index / AUTO_COLUMNS;
            let candidate = Pos2::new(
                32.0 + column as f32 * GRID_STEP.x,
                32.0 + row as f32 * GRID_STEP.y,
            );
            let overlaps = self.positions.values().any(|other| {
                (other.x - candidate.x).abs() < TILE_SIZE.x
                    && (other.y - candidate.y).abs() < TILE_SIZE.y
            });
            if !overlaps || index >= limit {
                return candidate;
            }
            index += 1;
        }
    }

    /// Rebuilds the derived directory tree when the scanned file list changed.
    fn ensure_tree(&mut self, files: &[FileEntry]) -> bool {
        let sig = tree_signature(files, self.loaded_root.as_deref());
        if self.tree_sig == Some(sig) && self.tree.is_some() {
            return false;
        }

        let label = root_label(self.loaded_root.as_deref());
        let tree = DirTree::build(files, label);
        let valid: HashSet<String> = tree.nodes.keys().cloned().collect();
        self.folder_positions
            .retain(|id, _| valid.contains(id.as_str()));
        self.collapsed.retain(|id| valid.contains(id.as_str()));
        self.collapse_anim
            .retain(|id, _| valid.contains(id.as_str()));
        self.file_index = files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.rel.clone(), index))
            .collect();

        self.tree = Some(tree);
        self.tree_sig = Some(sig);
        self.links.clear();
        self.links_rx = None;
        self.links_sig = None;
        self.links_scanning = false;
        true
    }

    /// Places every folder and file on the left-to-right tree grid.
    fn tree_layout(&mut self, files: &[FileEntry]) {
        self.ensure_tree(files);

        let mut positions = BTreeMap::new();
        let mut folders = BTreeMap::new();
        {
            let Some(tree) = self.tree.as_ref() else {
                return;
            };
            let mut row = 0usize;
            for id in &tree.order {
                let Some(node) = tree.nodes.get(id) else {
                    continue;
                };
                folders.insert(
                    id.clone(),
                    Pos2::new(
                        TREE_ORIGIN.x + node.depth as f32 * TREE_COL_STEP,
                        TREE_ORIGIN.y + row as f32 * TREE_ROW_STEP,
                    ),
                );
                row += 1;
                for rel in &node.files {
                    positions.insert(
                        rel.clone(),
                        Pos2::new(
                            TREE_ORIGIN.x + (node.depth as f32 + 1.0) * TREE_COL_STEP,
                            TREE_ORIGIN.y + row as f32 * TREE_ROW_STEP,
                        ),
                    );
                    row += 1;
                }
            }
        }

        self.positions = positions;
        self.folder_positions = folders;
        self.dirty = true;
    }

    /// Gives folders that were created after the last layout a sensible default slot.
    fn ensure_folder_positions(&mut self, tree: &DirTree) {
        let mut row = 0usize;
        for id in &tree.order {
            let Some(node) = tree.nodes.get(id) else {
                continue;
            };
            if !self.folder_positions.contains_key(id) {
                self.folder_positions.insert(
                    id.clone(),
                    Pos2::new(
                        TREE_ORIGIN.x + node.depth as f32 * TREE_COL_STEP,
                        TREE_ORIGIN.y + row as f32 * TREE_ROW_STEP,
                    ),
                );
            }
            row += 1 + node.files.len();
        }
    }

    /// Advances the smooth collapse/expand animation for every folder.
    fn animate_collapse(&mut self, tree: &DirTree, ctx: &egui::Context) {
        let dt = animations::dt(ctx);
        let mut animating = false;
        for id in &tree.order {
            let target = if self.collapsed.contains(id) { 0.0 } else { 1.0 };
            let value = self
                .collapse_anim
                .entry(id.clone())
                .or_insert(target);
            let next = animations::smooth_lerp(*value, target, 18.0, dt);
            if (next - target).abs() > 0.001 {
                *value = next;
                animating = true;
            } else {
                *value = target;
            }
        }
        animations::repaint_while(ctx, animating);
    }

    /// Computes the visibility factor of every folder from its ancestors' animations.
    fn compute_visibility(&mut self, tree: &DirTree) {
        self.node_vis.clear();
        for id in &tree.order {
            let Some(node) = tree.nodes.get(id) else {
                continue;
            };
            let factor = match node.parent.as_deref() {
                Some(parent) => {
                    self.node_vis.get(parent).copied().unwrap_or(1.0)
                        * self.collapse_anim.get(parent).copied().unwrap_or(1.0)
                }
                None => 1.0,
            };
            self.node_vis.insert(id.clone(), factor);
        }
    }

    /// Marks folders that match the filter directly or through a descendant.
    fn compute_folder_matches(&mut self, tree: &DirTree) {
        self.folder_match.clear();
        let needle = self.filter.trim();
        for id in tree.order.iter().rev() {
            let Some(node) = tree.nodes.get(id) else {
                continue;
            };
            let mut matched = needle.is_empty()
                || contains_ci(&node.name, needle)
                || contains_ci(id, needle);
            if !matched {
                for rel in &node.files {
                    if contains_ci(rel, needle) {
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                for child in &node.folders {
                    if self.folder_match.get(child).copied().unwrap_or(false) {
                        matched = true;
                        break;
                    }
                }
            }
            self.folder_match.insert(id.clone(), matched);
        }
    }

    /// Visibility factor of everything inside a folder.
    fn folder_child_factor(&self, id: &str) -> f32 {
        self.node_vis.get(id).copied().unwrap_or(1.0)
            * self.collapse_anim.get(id).copied().unwrap_or(1.0)
    }

    /// Visibility factor of a file tile.
    fn file_factor(&self, rel: &str) -> f32 {
        let parent = rel.rsplit_once('/').map(|(parent, _)| parent).unwrap_or("");
        self.folder_child_factor(parent)
    }

    /// Zooms by `factor` while keeping the world point under `anchor` fixed.
    fn zoom_at(&mut self, area: Rect, anchor: Pos2, factor: f32) {
        let world = (anchor - area.min - self.target_pan) / self.target_zoom;
        let zoom = (self.target_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (zoom - self.target_zoom).abs() > f32::EPSILON {
            self.target_zoom = zoom;
            self.target_pan = anchor - area.min - world * zoom;
        }
    }

    /// Smoothly approaches the pan and zoom targets with exponential damping.
    fn damp(&mut self, ctx: &egui::Context) {
        let dt = animations::dt(ctx);
        let mut animating = false;

        let pan = Vec2::new(
            animations::smooth_lerp(self.pan.x, self.target_pan.x, 30.0, dt),
            animations::smooth_lerp(self.pan.y, self.target_pan.y, 30.0, dt),
        );
        if (pan - self.target_pan).length() > 0.05 {
            self.pan = pan;
            animating = true;
        } else {
            self.pan = self.target_pan;
        }

        let zoom = animations::smooth_lerp(self.zoom, self.target_zoom, 24.0, dt);
        if (zoom - self.target_zoom).abs() > 0.0005 {
            self.zoom = zoom;
            animating = true;
        } else {
            self.zoom = self.target_zoom;
        }

        animations::repaint_while(ctx, animating);
    }

    /// Advances the 280 Hz hover glow of folders and files.
    fn update_glows(&mut self, ctx: &egui::Context, dt: f32) {
        let mut folders: Vec<String> = Vec::new();
        if let Some(id) = &self.hovered_folder {
            folders.push(id.clone());
        }
        if let Some(id) = &self.dragged_folder {
            if !folders.contains(id) {
                folders.push(id.clone());
            }
        }

        let mut files: Vec<String> = Vec::new();
        if let Some(rel) = &self.hovered_file {
            files.push(rel.clone());
        }
        if let Some(rel) = &self.dragged_file {
            if !files.contains(rel) {
                files.push(rel.clone());
            }
        }
        if let Some(rel) = &self.selected {
            if !files.contains(rel) {
                files.push(rel.clone());
            }
        }

        let mut moving = animate_glow_map(&mut self.folder_glow, &folders, dt);
        moving |= animate_glow_map(&mut self.file_glow, &files, dt);
        animations::repaint_while(ctx, moving);
    }

    /// Polls or starts the light dependency-link scan.
    fn ensure_links(&mut self, ctx: &egui::Context, files: &[FileEntry]) {
        if !self.links_on {
            return;
        }

        if let Some(rx) = self.links_rx.take() {
            match rx.try_recv() {
                Ok(links) => {
                    self.links = links;
                    self.links_scanning = false;
                    ctx.request_repaint();
                }
                Err(TryRecvError::Empty) => {
                    self.links_rx = Some(rx);
                    self.links_scanning = true;
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(TryRecvError::Disconnected) => {
                    self.links_scanning = false;
                }
            }
        }

        if self.links_rx.is_some() {
            return;
        }
        let sig = self.tree_sig.unwrap_or(0);
        if self.links_sig == Some(sig) {
            return;
        }
        if files.is_empty() {
            self.links.clear();
            self.links_sig = Some(sig);
            return;
        }

        let payload: Vec<(String, PathBuf)> = files
            .iter()
            .map(|file| (file.rel.clone(), file.path.clone()))
            .collect();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let links = scan_dependency_links(&payload);
            let _ = tx.send(links);
        });
        self.links_rx = Some(rx);
        self.links_sig = Some(sig);
        self.links_scanning = true;
        ctx.request_repaint_after(Duration::from_millis(120));
    }

    /// Relative path of the file tile selected by the last click.
    pub fn selected_file(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Draws the canvas and reports file open, creation and rename intents.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        files: &[FileEntry],
        ctx: &egui::Context,
    ) -> CanvasOutcome {
        let mut outcome = CanvasOutcome::default();
        let area = ui.available_rect_before_wrap();
        if area.width() < 2.0 || area.height() < 2.0 {
            return outcome;
        }

        self.ensure_tree(files);
        let tree_opt = self.tree.take();
        if let Some(tree) = tree_opt.as_ref() {
            self.animate_collapse(tree, ctx);
            self.compute_visibility(tree);
            self.compute_folder_matches(tree);
            self.ensure_folder_positions(tree);
        }
        self.ensure_links(ctx, files);

        // Allocate the background first so tile widgets are hit-tested on top.
        let background = ui.allocate_rect(area, Sense::click_and_drag());
        let toolbar_rect = toolbar_bar_rect(area);
        let hud_rect = hud_rect(area);
        let pointer = ctx.pointer_hover_pos().filter(|pos| area.contains(*pos));
        let over_hud = pointer.is_some_and(|pos| hud_rect.contains(pos));
        let over_toolbar = pointer.is_some_and(|pos| toolbar_rect.contains(pos));

        // Zoom around the pointer with the wheel or a pinch gesture.
        if let Some(anchor) = pointer {
            if !over_hud && !over_toolbar {
                let (scroll_y, pinch) =
                    ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
                let factor = if pinch != 1.0 && pinch > 0.0 {
                    pinch
                } else if scroll_y.abs() > 0.01 {
                    (scroll_y * 0.0022).exp()
                } else {
                    1.0
                };
                if (factor - 1.0).abs() > f32::EPSILON {
                    self.zoom_at(area, anchor, factor);
                }
            }
        }

        // Pan by dragging empty space; tiles win hit-testing so they never pan.
        if background.dragged() && !over_hud && !over_toolbar {
            self.target_pan += background.drag_delta();
        }
        if background.clicked() {
            self.selected = None;
        }

        self.damp(ctx);

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0, palette::tab_bar());

        // Dotted grid, culled to the visible area.
        let spacing = DOT_SPACING * self.zoom;
        if spacing >= 4.0 {
            let dot_radius = (1.1 * self.zoom).clamp(0.6, 1.6);
            let origin = area.min + self.pan;
            let mut x = origin.x + ((area.left() - origin.x) / spacing).floor() * spacing;
            while x <= area.right() {
                let mut y = origin.y + ((area.top() - origin.y) / spacing).floor() * spacing;
                while y <= area.bottom() {
                    painter.circle_filled(Pos2::new(x, y), dot_radius, palette::grid_dot());
                    y += spacing;
                }
                x += spacing;
            }
        }

        self.hovered_folder = None;
        self.dragged_folder = None;
        self.hovered_file = None;
        self.dragged_file = None;

        let mut hovered_block = false;
        let mut resizing_block = false;

        // Group blocks sit behind curves, folder nodes and file tiles.
        let mut index = 0;
        while index < self.blocks.len() {
            let block = self.blocks[index].clone();
            let world = Rect::from_min_size(
                Pos2::new(block.x, block.y),
                Vec2::new(block.w, block.h),
            );
            let rect = Rect::from_min_size(
                area.min + self.pan + world.min.to_vec2() * self.zoom,
                world.size() * self.zoom,
            );
            if !rect.intersects(area.expand(8.0)) {
                index += 1;
                continue;
            }
            let header_height = (BLOCK_HEADER * self.zoom).clamp(20.0, BLOCK_HEADER);
            let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_height));
            let response = ui.interact(
                header,
                egui::Id::new(("nodcode_block", block.id.as_str())),
                Sense::click_and_drag(),
            );

            if response.drag_started() {
                self.drag_block = Some(index);
                self.drag_members = self
                    .positions
                    .iter()
                    .filter(|(_, pos)| world.contains(**pos + TILE_SIZE * 0.5))
                    .map(|(rel, _)| rel.clone())
                    .collect();
            }
            if response.dragged() && self.drag_block == Some(index) {
                let delta = ui.input(|input| input.pointer.delta()) / self.zoom;
                self.blocks[index].x += delta.x;
                self.blocks[index].y += delta.y;
                for rel in &self.drag_members {
                    if let Some(pos) = self.positions.get_mut(rel) {
                        *pos += delta;
                    }
                }
                self.dirty = true;
            }
            if response.drag_stopped() {
                self.drag_block = None;
                self.drag_members.clear();
            }
            if response.secondary_clicked() || response.double_clicked() {
                self.rename = Some(RenameState {
                    target: RenameTarget::Block(index),
                    buffer: block.title.clone(),
                });
            }

            // Repaint at the updated geometry so drags feel immediate.
            let block = self.blocks[index].clone();
            let world = Rect::from_min_size(
                Pos2::new(block.x, block.y),
                Vec2::new(block.w, block.h),
            );
            let rect = Rect::from_min_size(
                area.min + self.pan + world.min.to_vec2() * self.zoom,
                world.size() * self.zoom,
            );
            let header_height = (BLOCK_HEADER * self.zoom).clamp(20.0, BLOCK_HEADER);
            let active = response.hovered() || response.dragged();
            if active {
                hovered_block = true;
            }

            let block_fill = palette::card();
            painter.rect_filled(
                rect,
                CornerRadius::same(BLOCK_RADIUS),
                Color32::from_rgba_unmultiplied(
                    block_fill.r(),
                    block_fill.g(),
                    block_fill.b(),
                    BLOCK_FILL_ALPHA,
                ),
            );
            painter.rect_stroke(
                rect,
                CornerRadius::same(BLOCK_RADIUS),
                Stroke::new(
                    if active { 1.2_f32 } else { 1.0_f32 },
                    if active { palette::accent() } else { palette::border() },
                ),
                StrokeKind::Inside,
            );

            let pad = (14.0 * self.zoom).clamp(6.0, 16.0);
            painter.text(
                Pos2::new(rect.left() + pad, rect.top() + header_height * 0.5),
                egui::Align2::LEFT_CENTER,
                &block.title,
                FontId::proportional((13.0 * self.zoom).clamp(9.0, 14.0)),
                if active { palette::text() } else { palette::text_muted() },
            );

            // Bottom-right resize handle.
            let handle_size = (14.0 * self.zoom).clamp(9.0, 16.0);
            let handle = Rect::from_min_size(
                rect.max - Vec2::splat(handle_size),
                Vec2::splat(handle_size),
            );
            let resize = ui.interact(
                handle,
                egui::Id::new(("nodcode_block_resize", block.id.as_str())),
                Sense::drag(),
            );
            if resize.hovered() || resize.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                hovered_block = true;
            }
            if resize.dragged() {
                resizing_block = true;
                let delta = ui.input(|input| input.pointer.delta()) / self.zoom;
                self.blocks[index].w = (self.blocks[index].w + delta.x).max(BLOCK_MIN.x);
                self.blocks[index].h = (self.blocks[index].h + delta.y).max(BLOCK_MIN.y);
                self.dirty = true;
            }
            painter.rect_filled(
                handle.shrink(handle_size * 0.28),
                CornerRadius::same(3),
                if resize.hovered() { palette::accent() } else { palette::border() },
            );

            index += 1;
        }

        // Folder node interaction pass.
        if let Some(tree) = tree_opt.as_ref() {
            for id in &tree.order {
                let factor = self.node_vis.get(id).copied().unwrap_or(1.0);
                if factor <= 0.5 {
                    continue;
                }
                let Some(position) = self.folder_positions.get(id).copied() else {
                    continue;
                };
                let rect = folder_rect(area, self.pan, self.zoom, position);
                if !rect.intersects(area.expand(8.0)) {
                    continue;
                }
                let response = ui.interact(
                    rect,
                    egui::Id::new(("nodcode_folder", id.as_str())),
                    Sense::click_and_drag(),
                );
                let chevron_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 18.0 * self.zoom, rect.center().y),
                    Vec2::splat((26.0 * self.zoom).max(14.0)),
                );
                let chevron = ui.interact(
                    chevron_rect,
                    egui::Id::new(("nodcode_folder_chevron", id.as_str())),
                    Sense::click(),
                );

                if response.hovered() || response.dragged() || chevron.hovered() {
                    self.hovered_folder = Some(id.clone());
                }
                if response.dragged() {
                    self.dragged_folder = Some(id.clone());
                    let delta = response.drag_delta() / self.zoom;
                    if let Some(stored) = self.folder_positions.get_mut(id) {
                        *stored += delta;
                        self.dirty = true;
                    }
                }

                let toggle = chevron.clicked()
                    || (!chevron.hovered() && response.double_clicked());
                if toggle {
                    if self.collapsed.contains(id) {
                        self.collapsed.remove(id);
                    } else {
                        self.collapsed.insert(id.clone());
                    }
                    self.dirty = true;
                    ctx.request_repaint();
                }
            }
        }

        // File tile interaction pass.
        if let Some(tree) = tree_opt.as_ref() {
            for id in &tree.order {
                let parent_factor = self.folder_child_factor(id);
                if parent_factor <= 0.5 {
                    continue;
                }
                let Some(node) = tree.nodes.get(id) else {
                    continue;
                };
                for rel in &node.files {
                    let Some(position) = self.positions.get(rel).copied() else {
                        continue;
                    };
                    let rect = tile_rect(area, self.pan, self.zoom, position);
                    if !rect.intersects(area.expand(8.0)) {
                        continue;
                    }
                    let response = ui.interact(
                        rect,
                        egui::Id::new(("nodcode_tile", rel.as_str())),
                        Sense::click_and_drag(),
                    );

                    if response.hovered() || response.dragged() {
                        self.hovered_file = Some(rel.clone());
                    }
                    if response.dragged() {
                        self.dragged_file = Some(rel.clone());
                        let delta = response.drag_delta() / self.zoom;
                        if let Some(stored) = self.positions.get_mut(rel) {
                            *stored += delta;
                            self.dirty = true;
                        }
                    }
                    if response.clicked() {
                        self.selected = Some(rel.clone());
                    }
                    if response.double_clicked() {
                        self.selected = Some(rel.clone());
                        if let Some(&file_index) = self.file_index.get(rel) {
                            if let Some(file) = files.get(file_index) {
                                outcome.open = Some(file.path.clone());
                            }
                        }
                    }
                    if response.secondary_clicked() {
                        self.selected = Some(rel.clone());
                        self.rename = Some(RenameState {
                            target: RenameTarget::File(rel.clone()),
                            buffer: rel.clone(),
                        });
                    }
                }
            }
        }

        // Advance the 280 Hz hover glow before painting curves and nodes.
        self.update_glows(ctx, animations::dt(ctx));

        // Optional dependency curves in deep violet (#7C3AED).
        let mut link_count = 0usize;
        if self.links_on {
            for (from, to) in &self.links {
                let from_factor = self.file_factor(from);
                let to_factor = self.file_factor(to);
                if from_factor <= 0.05 || to_factor <= 0.05 {
                    continue;
                }
                let (Some(from_pos), Some(to_pos)) = (
                    self.positions.get(from).copied(),
                    self.positions.get(to).copied(),
                ) else {
                    continue;
                };
                let from_rect = tile_rect(area, self.pan, self.zoom, from_pos);
                let to_rect = tile_rect(area, self.pan, self.zoom, to_pos);
                if !from_rect.intersects(area.expand(60.0))
                    && !to_rect.intersects(area.expand(60.0))
                {
                    continue;
                }
                let points = bezier_points(from_rect.right_center(), to_rect.left_center());
                let glow = self
                    .file_glow
                    .get(from)
                    .map_or(0.0, |glow| glow.value)
                    .max(self.file_glow.get(to).map_or(0.0, |glow| glow.value));
                let color = mix(palette::accent_deep(), palette::accent(), glow);
                let alpha = (140.0 + 100.0 * glow).clamp(0.0, 255.0) as u8;
                let mut link_painter = painter.clone();
                link_painter.set_opacity(from_factor.min(to_factor));
                link_painter.add(CubicBezierShape::from_points_stroke(
                    points,
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(
                        1.2 + 0.8 * glow,
                        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
                    ),
                ));
                link_count += 1;
            }
        }

        // Smooth cubic Bezier connections from parent folders to visible children.
        if let Some(tree) = tree_opt.as_ref() {
            for id in &tree.order {
                let edge_factor = self.folder_child_factor(id);
                if edge_factor <= 0.01 {
                    continue;
                }
                let Some(position) = self.folder_positions.get(id).copied() else {
                    continue;
                };
                let Some(node) = tree.nodes.get(id) else {
                    continue;
                };
                let parent_rect = folder_rect(area, self.pan, self.zoom, position);
                let start = parent_rect.right_center();
                let parent_glow = self.folder_glow.get(id).map_or(0.0, |glow| glow.value);

                for child in &node.folders {
                    let factor = self.node_vis.get(child).copied().unwrap_or(0.0);
                    if factor <= 0.01 {
                        continue;
                    }
                    let Some(child_pos) = self.folder_positions.get(child).copied() else {
                        continue;
                    };
                    let child_rect = folder_rect(area, self.pan, self.zoom, child_pos);
                    if !child_rect.intersects(area.expand(24.0)) {
                        continue;
                    }
                    let glow = parent_glow.max(
                        self.folder_glow.get(child).map_or(0.0, |glow| glow.value),
                    );
                    draw_tree_curve(&painter, start, child_rect.left_center(), factor, glow);
                }

                for rel in &node.files {
                    let Some(file_pos) = self.positions.get(rel).copied() else {
                        continue;
                    };
                    let file_rect = tile_rect(area, self.pan, self.zoom, file_pos);
                    if !file_rect.intersects(area.expand(24.0)) {
                        continue;
                    }
                    let glow = parent_glow.max(
                        self.file_glow.get(rel).map_or(0.0, |glow| glow.value),
                    );
                    draw_tree_curve(
                        &painter,
                        start,
                        file_rect.left_center(),
                        edge_factor,
                        glow,
                    );
                }
            }
        }

        // Folder nodes.
        let mut node_count = 0usize;
        if let Some(tree) = tree_opt.as_ref() {
            for id in &tree.order {
                let factor = self.node_vis.get(id).copied().unwrap_or(1.0);
                if factor <= 0.01 {
                    continue;
                }
                let Some(node) = tree.nodes.get(id) else {
                    continue;
                };
                let Some(position) = self.folder_positions.get(id).copied() else {
                    continue;
                };
                let rect = folder_rect(area, self.pan, self.zoom, position);
                if !rect.intersects(area.expand(8.0)) {
                    continue;
                }
                if factor > 0.5 {
                    node_count += 1;
                }

                let glow = self.folder_glow.get(id).map_or(0.0, |glow| glow.value);
                let matched = self.folder_match.get(id).copied().unwrap_or(true);
                let opacity = factor * if matched { 1.0 } else { 0.22 };
                let mut p = painter.clone();
                p.set_opacity(opacity);

                let radius = CornerRadius::same(FOLDER_RADIUS);
                if glow > 0.01 {
                    p.rect_stroke(
                        rect.expand(1.5 + glow * 2.0),
                        radius,
                        Stroke::new(1.0_f32, palette::accent_alpha((glow * 80.0) as u8)),
                        StrokeKind::Outside,
                    );
                }
                p.rect_filled(rect, radius, mix(palette::card(), palette::tile(), glow));
                p.rect_stroke(
                    rect,
                    radius,
                    Stroke::new(1.0_f32, mix(palette::border(), palette::accent(), glow)),
                    StrokeKind::Inside,
                );

                // Collapse/expand chevron, drawn as crisp vector strokes.
                let center = Pos2::new(rect.left() + 18.0 * self.zoom, rect.center().y);
                let size = (4.2 * self.zoom).clamp(2.8, 4.8);
                let chevron_color = mix(palette::text_muted(), palette::accent(), glow);
                let chevron_stroke =
                    Stroke::new((1.4 * self.zoom).clamp(1.0, 1.8), chevron_color);
                if self.collapsed.contains(id) {
                    p.line_segment(
                        [
                            Pos2::new(center.x - size * 0.5, center.y - size),
                            Pos2::new(center.x + size * 0.5, center.y),
                        ],
                        chevron_stroke,
                    );
                    p.line_segment(
                        [
                            Pos2::new(center.x + size * 0.5, center.y),
                            Pos2::new(center.x - size * 0.5, center.y + size),
                        ],
                        chevron_stroke,
                    );
                } else {
                    p.line_segment(
                        [
                            Pos2::new(center.x - size, center.y - size * 0.5),
                            Pos2::new(center.x, center.y + size * 0.5),
                        ],
                        chevron_stroke,
                    );
                    p.line_segment(
                        [
                            Pos2::new(center.x, center.y + size * 0.5),
                            Pos2::new(center.x + size, center.y - size * 0.5),
                        ],
                        chevron_stroke,
                    );
                }

                // Folder badge with a vector folder icon.
                let badge_size = (22.0 * self.zoom).clamp(14.0, 24.0);
                let badge = Rect::from_center_size(
                    Pos2::new(rect.left() + 42.0 * self.zoom, rect.center().y),
                    Vec2::splat(badge_size),
                );
                p.rect_filled(
                    badge,
                    CornerRadius::same(palette::RADIUS_TILE),
                    mix(palette::tile(), palette::accent_deep(), 0.30 + glow * 0.40),
                );
                icons::paint(
                    &p,
                    badge.center(),
                    badge_size * 0.58,
                    mix(palette::accent(), palette::text(), glow * 0.35),
                    Icon::Folder,
                );

                // Folder name and child count.
                let name_x = rect.left() + 58.0 * self.zoom;
                let max_width = (rect.right() - name_x - 12.0 * self.zoom).max(8.0);
                let name = elided(
                    ui,
                    &node.name,
                    FontId::proportional((13.0 * self.zoom).clamp(8.0, 14.0)),
                    palette::text(),
                    max_width,
                );
                p.galley(
                    Pos2::new(name_x, rect.top() + rect.height() * 0.16),
                    name,
                    palette::text(),
                );
                let count_text = format!("{} children", fmt_num(node.child_count as u64));
                let count = elided(
                    ui,
                    &count_text,
                    FontId::proportional((10.5 * self.zoom).clamp(7.0, 11.0)),
                    palette::text_muted(),
                    max_width,
                );
                p.galley(
                    Pos2::new(name_x, rect.top() + rect.height() * 0.56),
                    count,
                    palette::text_muted(),
                );

                // Connection ports.
                let port = (PORT_RADIUS * self.zoom).clamp(2.0, 4.5);
                let port_color = mix(palette::border(), palette::accent(), glow);
                let port_ring = mix(palette::border(), palette::accent(), glow);
                let draw_port = |center: Pos2| {
                    p.circle_filled(center, port + 0.8, mix(palette::card(), palette::tile(), glow));
                    p.circle_filled(center, port, port_color);
                    p.circle_stroke(center, port + 0.8, Stroke::new(0.8_f32, port_ring));
                };
                draw_port(rect.right_center());
                if node.parent.is_some() {
                    draw_port(rect.left_center());
                }
            }
        }

        // Rich file tiles.
        if let Some(tree) = tree_opt.as_ref() {
            let needle = self.filter.trim();
            for id in &tree.order {
                let parent_factor = self.folder_child_factor(id);
                if parent_factor <= 0.01 {
                    continue;
                }
                let Some(node) = tree.nodes.get(id) else {
                    continue;
                };
                for rel in &node.files {
                    let Some(&file_index) = self.file_index.get(rel) else {
                        continue;
                    };
                    let Some(file) = files.get(file_index) else {
                        continue;
                    };
                    let Some(position) = self.positions.get(rel).copied() else {
                        continue;
                    };
                    let rect = tile_rect(area, self.pan, self.zoom, position);
                    if !rect.intersects(area.expand(8.0)) {
                        continue;
                    }
                    if parent_factor > 0.5 {
                        node_count += 1;
                    }

                    let matched = needle.is_empty() || contains_ci(&file.rel, needle);
                    let opacity = parent_factor * if matched { 1.0 } else { 0.22 };
                    let glow = self.file_glow.get(rel).map_or(0.0, |glow| glow.value);
                    let fill = mix(palette::card(), palette::tile(), glow);
                    let radius = CornerRadius::same(TILE_RADIUS);

                    let mut p = painter.clone();
                    p.set_opacity(opacity);
                    p.add(TILE_SHADOW.as_shape(rect, radius));
                    if glow > 0.01 {
                        p.rect_stroke(
                            rect.expand(1.2 + glow * 2.0),
                            radius,
                            Stroke::new(1.0_f32, palette::accent_alpha((glow * 80.0) as u8)),
                            StrokeKind::Outside,
                        );
                    }
                    p.rect_filled(rect, radius, fill);
                    p.rect_stroke(
                        rect,
                        radius,
                        Stroke::new(1.0_f32, palette::border()),
                        StrokeKind::Inside,
                    );
                    if glow > 0.01 {
                        p.rect_stroke(
                            rect,
                            radius,
                            Stroke::new(
                                1.0 + glow * 0.8,
                                mix(palette::border(), palette::accent(), glow),
                            ),
                            StrokeKind::Inside,
                        );
                    }
                    if rect.height() > 40.0 && rect.width() > 60.0 {
                        draw_tile_content(ui, &p, rect, file, self.zoom);
                    }
                    let port = (PORT_RADIUS * self.zoom).clamp(2.0, 4.5);
                    let port_color = mix(palette::border(), palette::accent(), glow);
                    let port_ring = mix(palette::border(), palette::accent(), glow);
                    let center = rect.left_center();
                    p.circle_filled(center, port + 0.8, mix(palette::card(), palette::tile(), glow));
                    p.circle_filled(center, port, port_color);
                    p.circle_stroke(center, port + 0.8, Stroke::new(0.8_f32, port_ring));
                }
            }
        }

        if files.is_empty() && self.blocks.is_empty() {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                "No files to arrange",
                FontId::proportional(15.0),
                palette::text_muted(),
            );
        }

        // Floating bottom-center toolbar.
        let actions = toolbar(ui, &painter, area, self.zoom, self.links_on);
        if actions.zoom_out {
            self.zoom_at(area, area.center(), 1.0 / ZOOM_STEP);
        }
        if actions.zoom_in {
            self.zoom_at(area, area.center(), ZOOM_STEP);
        }
        if actions.reset {
            self.target_zoom = 1.0;
            self.target_pan = Vec2::ZERO;
        }
        if actions.toggle_links {
            self.links_on = !self.links_on;
            ctx.request_repaint();
        }
        if actions.new_block {
            self.add_block(area);
        }
        if actions.new_file {
            self.file_new = Some(String::new());
            self.file_new_starter = false;
        }

        // Floating top-right HUD with the inline node filter and live counters.
        draw_hud(
            ui,
            &painter,
            area,
            &mut self.filter,
            node_count,
            link_count,
            self.zoom,
            self.links_scanning,
        );

        self.tree = tree_opt;
        if actions.tree_layout {
            self.tree_layout(files);
        }

        self.rename_modal(ctx, &mut outcome);
        self.file_modal(ctx, &mut outcome);

        let dragging = self.dragged_file.is_some()
            || self.dragged_folder.is_some()
            || self.drag_block.is_some()
            || background.dragged()
            || resizing_block;
        if dragging || self.drag_block.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if self.hovered_file.is_some()
            || self.hovered_folder.is_some()
            || hovered_block
        {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        } else if background.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }

        // Persist the layout once the user releases a drag.
        if self.dirty && !dragging {
            if let Some(root) = self.loaded_root.clone().or_else(|| self.last_root.clone()) {
                self.save(&root);
                self.dirty = false;
            }
        }

        outcome
    }

    /// Adds a group block in the middle of the visible canvas.
    fn add_block(&mut self, area: Rect) {
        let size = Vec2::new(420.0, 260.0);
        let center = (area.center() - area.min - self.pan) / self.zoom;
        let world = center - size * 0.5;
        self.block_seq += 1;
        self.blocks.push(Block {
            id: format!("block-{}", self.block_seq),
            title: format!("Block {}", fmt_num(self.block_seq as u64)),
            x: world.x,
            y: world.y,
            w: size.x,
            h: size.y,
        });
        self.dirty = true;
    }

    /// Draws the compact rename modal and applies its result.
    fn rename_modal(&mut self, ctx: &egui::Context, outcome: &mut CanvasOutcome) {
        let Some(mut state) = self.rename.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;

        let frame = egui::Frame::new()
            .fill(palette::card())
            .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
            .inner_margin(egui::Margin::same(16));
        egui::Window::new("nodcode_rename_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    egui::RichText::new("Rename")
                        .size(14.0)
                        .color(palette::text()),
                );
                ui.add_space(8.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut state.buffer)
                        .desired_width(f32::INFINITY)
                        .text_color(palette::text()),
                );
                if !response.has_focus() {
                    response.request_focus();
                }
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if modal_button(ui, "Rename", true).clicked() {
                            submit = true;
                        }
                        if modal_button(ui, "Cancel", false).clicked() {
                            close = true;
                        }
                    });
                });
            });

        if close {
            return;
        }

        if submit {
            let value = state.buffer.trim().to_string();
            if !value.is_empty() {
                match &state.target {
                    RenameTarget::Block(index) => {
                        if let Some(block) = self.blocks.get_mut(*index) {
                            block.title = value;
                            self.dirty = true;
                        }
                        return;
                    }
                    RenameTarget::File(old) => {
                        let normalized = value.replace('\\', "/");
                        if normalized != *old
                            && !normalized.starts_with('/')
                            && !normalized.contains("..")
                        {
                            outcome.rename_file = Some((old.clone(), normalized));
                            return;
                        }
                    }
                }
            }
        }

        self.rename = Some(state);
    }

    /// Draws the "+ File" modal, including its language selector.
    fn file_modal(&mut self, ctx: &egui::Context, outcome: &mut CanvasOutcome) {
        let Some(mut buffer) = self.file_new.take() else {
            return;
        };
        let mut starter = self.file_new_starter;
        let mut close = false;
        let mut submit = false;

        let frame = egui::Frame::new()
            .fill(palette::card())
            .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
            .inner_margin(egui::Margin::same(16));
        egui::Window::new("nodcode_new_file_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    egui::RichText::new("New File")
                        .size(14.0)
                        .color(palette::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut buffer)
                            .hint_text("src/ui.rs")
                            .desired_width((ui.available_width() - 88.0).max(140.0))
                            .text_color(palette::text()),
                    );
                    if !response.has_focus() {
                        response.request_focus();
                    }
                    canvas_language_pill(ui, Language::from_path(Path::new(buffer.trim())));
                });
                ui.add_space(6.0);
                ui.checkbox(
                    &mut starter,
                    egui::RichText::new("Starter snippet")
                        .size(11.0)
                        .color(palette::text_muted()),
                );
                ui.add_space(8.0);
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if modal_button(ui, "Create", true).clicked() {
                            submit = true;
                        }
                        if modal_button(ui, "Cancel", false).clicked() {
                            close = true;
                        }
                    });
                });
            });

        if close {
            return;
        }

        if submit {
            let value = buffer.trim().replace('\\', "/");
            if !value.is_empty() && !value.starts_with('/') && !value.contains("..") {
                outcome.create_file = Some(value);
                outcome.create_starter = starter;
                return;
            }
        }

        self.file_new_starter = starter;
        self.file_new = Some(buffer);
    }
}

/// Small colored language pill shown beside the "+ File" input.
fn canvas_language_pill(ui: &mut egui::Ui, language: Language) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(82.0, 22.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(palette::RADIUS_TILE), palette::tile());
    painter.rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.circle_filled(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        3.2,
        language.color(),
    );
    painter.text(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        language.name(),
        FontId::proportional(9.5),
        palette::text_muted(),
    );
}

/// Compact accent button shared by the canvas modals.
fn modal_button(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::accent_deep(), palette::accent())
    } else {
        (palette::tile_hover(), palette::text_muted())
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.5).color(color))
            .fill(fill)
            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

/// Button presses produced by the floating toolbar in one frame.
#[derive(Default)]
struct ToolbarActions {
    zoom_out: bool,
    zoom_in: bool,
    reset: bool,
    tree_layout: bool,
    toggle_links: bool,
    new_file: bool,
    new_block: bool,
}

/// Draws the floating pill toolbar and reports which controls were pressed.
fn toolbar(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    area: Rect,
    zoom: f32,
    links_on: bool,
) -> ToolbarActions {
    let mut actions = ToolbarActions::default();
    let bar = toolbar_bar_rect(area);
    painter.rect_filled(bar, palette::RADIUS_PILL, palette::card());
    painter.rect_stroke(
        bar,
        palette::RADIUS_PILL,
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );

    let mut x = bar.left() + TOOLBAR_PAD;
    for (index, width) in TOOLBAR_WIDTHS.iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(x, bar.top()),
            Vec2::new(*width, TOOLBAR_HEIGHT),
        );
        x += width + TOOLBAR_GAP;

        // The zoom readout is informational only.
        if index == 1 {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                fmt_zoom(zoom),
                FontId::proportional(12.5),
                palette::accent(),
            );
            continue;
        }

        let (id, label) = match index {
            0 => ("nodcode_toolbar_out", ""),
            2 => ("nodcode_toolbar_in", ""),
            3 => ("nodcode_toolbar_reset", "Reset"),
            4 => ("nodcode_toolbar_tree", "Tree Layout"),
            5 => ("nodcode_toolbar_links", "Links"),
            6 => ("nodcode_toolbar_file", "+ File"),
            _ => ("nodcode_toolbar_block", "+ Block"),
        };
        let response = ui.interact(rect, egui::Id::new(id), Sense::click());
        let links_active = index == 5 && links_on;
        let accent = index >= 6;
        if links_active || accent {
            painter.rect_filled(rect, palette::RADIUS_PILL, palette::accent_deep());
        }
        if response.hovered() {
            painter.rect_filled(
                rect,
                palette::RADIUS_PILL,
                if links_active {
                    Color32::from_rgb(0x5B, 0x2B, 0xB8)
                } else {
                    palette::tile_hover()
                },
            );
        }
        let color = if links_active || accent {
            palette::accent()
        } else if response.hovered() {
            palette::text()
        } else {
            palette::text_muted()
        };

        // Vector icon plus a clean ASCII label, never a font-dependent glyph.
        let icon_size = 13.5_f32;
        let text = if label.is_empty() {
            None
        } else {
            Some(painter.layout_no_wrap(
                label.to_owned(),
                FontId::proportional(12.0),
                color,
            ))
        };
        let text_width = text.as_ref().map_or(0.0, |galley| galley.size().x);
        let gap = if text.is_some() { 5.0 } else { 0.0 };
        let total = icon_size + gap + text_width;
        let start = rect.center().x - total * 0.5;
        toolbar_icon(
            painter,
            index,
            Pos2::new(start + icon_size * 0.5, rect.center().y),
            icon_size,
            color,
        );
        if let Some(text) = text {
            painter.galley(
                Pos2::new(
                    start + icon_size + gap,
                    rect.center().y - text.size().y * 0.5,
                ),
                text,
                color,
            );
        }

        if response.clicked() {
            match index {
                0 => actions.zoom_out = true,
                2 => actions.zoom_in = true,
                3 => actions.reset = true,
                4 => actions.tree_layout = true,
                5 => actions.toggle_links = true,
                6 => actions.new_file = true,
                _ => actions.new_block = true,
            }
        }
    }
    actions
}

/// Paints the crisp vector icon of one toolbar control.
fn toolbar_icon(painter: &egui::Painter, index: usize, center: Pos2, size: f32, color: Color32) {
    let half = size.max(4.0) * 0.5;
    let stroke = Stroke::new((size * 0.11).clamp(1.1, 1.7), color);
    let point = |x: f32, y: f32| Pos2::new(center.x + x * half, center.y + y * half);

    match index {
        0 => {
            painter.line_segment([point(-0.58, 0.0), point(0.58, 0.0)], stroke);
        }
        2 => {
            painter.line_segment([point(-0.58, 0.0), point(0.58, 0.0)], stroke);
            painter.line_segment([point(0.0, -0.58), point(0.0, 0.58)], stroke);
        }
        3 => {
            let radius = half * 0.72;
            let mut arc = Vec::with_capacity(18);
            for step in 0..=16 {
                let angle = -0.8 + step as f32 / 16.0 * std::f32::consts::TAU * 0.82;
                arc.push(center + Vec2::new(angle.cos(), angle.sin()) * radius);
            }
            let tip = arc[0];
            painter.add(egui::Shape::line(arc, stroke));
            painter.line_segment([tip, tip + Vec2::new(-0.44, -0.34) * half], stroke);
            painter.line_segment([tip, tip + Vec2::new(0.34, -0.36) * half], stroke);
        }
        4 => {
            for (row, y) in [-0.52_f32, -0.18, 0.18, 0.52].iter().enumerate() {
                let indent = if row % 2 == 0 { 0.0 } else { 0.26 };
                painter.line_segment(
                    [point(-0.58 + indent, *y), point(0.58, *y)],
                    stroke,
                );
            }
        }
        5 => {
            painter.circle_stroke(point(-0.28, 0.0), half * 0.34, stroke);
            painter.circle_stroke(point(0.28, 0.0), half * 0.34, stroke);
            painter.line_segment([point(-0.06, 0.0), point(0.06, 0.0)], stroke);
        }
        6 => {
            icons::paint(painter, center, size, color, Icon::File);
        }
        _ => {
            let body = Rect::from_center_size(center, Vec2::splat(half * 1.42));
            painter.rect_stroke(body, CornerRadius::same(1), stroke, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(body.left(), body.top() + body.height() * 0.28),
                    Pos2::new(body.right(), body.top() + body.height() * 0.28),
                ],
                stroke,
            );
        }
    }
}

/// Draws the top-right HUD with the inline filter and live counters.
fn draw_hud(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    area: Rect,
    filter: &mut String,
    nodes: usize,
    links: usize,
    zoom: f32,
    scanning: bool,
) {
    let rect = hud_rect(area);
    painter.rect_filled(rect, palette::RADIUS_PILL, palette::card());
    painter.rect_stroke(
        rect,
        palette::RADIUS_PILL,
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );

    let field = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 13.0),
        Vec2::new(190.0, 26.0),
    );
    painter.rect_filled(field, CornerRadius::same(palette::RADIUS_TILE), palette::tile());
    icons::paint(
        painter,
        Pos2::new(field.left() + 13.0, field.center().y),
        13.0,
        palette::text_muted(),
        Icon::Search,
    );
    let input = Rect::from_min_max(
        Pos2::new(field.left() + 24.0, field.top()),
        Pos2::new(field.right() - 8.0, field.bottom()),
    );
    let _ = ui.put(
        input,
        egui::TextEdit::singleline(filter)
            .id(egui::Id::new("nodcode_filter"))
            .hint_text("Filter nodes")
            .frame(false)
            .margin(egui::Margin::same(0))
            .vertical_align(egui::Align::Center)
            .text_color(palette::text())
            .font(FontId::proportional(12.0)),
    );

    let label = if scanning {
        format!(
            "Nodes {}  |  Links {}  |  Scanning",
            fmt_num(nodes as u64),
            fmt_num(links as u64)
        )
    } else {
        format!(
            "Nodes {}  |  Links {}  |  {}",
            fmt_num(nodes as u64),
            fmt_num(links as u64),
            fmt_zoom(zoom)
        )
    };
    painter.text(
        Pos2::new(rect.right() - 14.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        label,
        FontId::proportional(11.5),
        palette::text_muted(),
    );
}

/// Floating top-right HUD rectangle.
fn hud_rect(area: Rect) -> Rect {
    let x = (area.right() - HUD_WIDTH - HUD_MARGIN).max(area.left() + HUD_MARGIN);
    Rect::from_min_size(
        Pos2::new(x, area.top() + HUD_MARGIN),
        Vec2::new(HUD_WIDTH, HUD_HEIGHT),
    )
}

/// Floating toolbar pill, centred horizontally above the bottom edge of `area`.
fn toolbar_bar_rect(area: Rect) -> Rect {
    let gaps = TOOLBAR_GAP * (TOOLBAR_WIDTHS.len() as f32 - 1.0);
    let total = TOOLBAR_WIDTHS.iter().sum::<f32>() + gaps + TOOLBAR_PAD * 2.0;
    Rect::from_min_size(
        Pos2::new(
            area.center().x - total * 0.5,
            area.bottom() - TOOLBAR_BOTTOM - TOOLBAR_HEIGHT,
        ),
        Vec2::new(total, TOOLBAR_HEIGHT),
    )
}

/// Computes a folder rectangle for a canvas-space position.
fn folder_rect(area: Rect, pan: Vec2, zoom: f32, position: Pos2) -> Rect {
    Rect::from_min_size(
        area.min + pan + position.to_vec2() * zoom,
        FOLDER_SIZE * zoom,
    )
}

/// Computes a file tile rectangle for a canvas-space position.
fn tile_rect(area: Rect, pan: Vec2, zoom: f32, position: Pos2) -> Rect {
    Rect::from_min_size(
        area.min + pan + position.to_vec2() * zoom,
        TILE_SIZE * zoom,
    )
}

/// Cubic Bezier control points for a smooth left-to-right connection.
fn bezier_points(start: Pos2, end: Pos2) -> [Pos2; 4] {
    let dx = ((end.x - start.x).abs() * 0.5).max(48.0);
    [
        start,
        Pos2::new(start.x + dx, start.y),
        Pos2::new(end.x - dx, end.y),
        end,
    ]
}

/// Paints one smooth tree connection, glowing when either endpoint is active.
fn draw_tree_curve(
    painter: &egui::Painter,
    start: Pos2,
    end: Pos2,
    opacity: f32,
    glow: f32,
) {
    let points = bezier_points(start, end);
    let mut p = painter.clone();
    p.set_opacity(opacity);
    if glow > 0.01 {
        p.add(CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            Stroke::new(6.0_f32, palette::accent_alpha((glow * 56.0) as u8)),
        ));
    }
    p.add(CubicBezierShape::from_points_stroke(
        points,
        false,
        Color32::TRANSPARENT,
        Stroke::new(
            1.5 + glow * 0.5,
            mix(palette::border(), palette::accent(), glow),
        ),
    ));
}

/// Paints the accent strip, language/folder badges, file name and detail line.
fn draw_tile_content(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    file: &FileEntry,
    zoom: f32,
) {
    let language_color = file.language.color();

    // Left language accent strip, clipped by the tile radius.
    let strip_width = (4.0 * zoom).clamp(3.0, 5.0);
    painter.rect_filled(
        Rect::from_min_max(rect.min, Pos2::new(rect.left() + strip_width, rect.bottom())),
        CornerRadius {
            nw: TILE_RADIUS,
            sw: TILE_RADIUS,
            ne: 0,
            se: 0,
        },
        language_color,
    );

    let pad = (13.0 * zoom).clamp(7.0, 15.0);
    let left = rect.left() + strip_width + pad;
    let inner_width = (rect.right() - pad - left).max(8.0);
    let top = rect.top() + pad * 0.80;

    // Folder badge, anchored to the top-right corner.
    let folder_name = parent_folder_name(&file.rel);
    let folder_font = FontId::proportional((9.5 * zoom).clamp(7.0, 10.5));
    let folder = elided(
        ui,
        folder_name,
        folder_font,
        palette::text_muted(),
        (inner_width * 0.42).max(20.0),
    );
    let folder_badge_width = folder.size().x + 24.0;
    let folder_badge_height = (folder.size().y + 6.0).max(15.0);
    let folder_badge = Rect::from_min_size(
        Pos2::new(rect.right() - pad - folder_badge_width, top - 1.0),
        Vec2::new(folder_badge_width, folder_badge_height),
    );
    painter.rect_filled(
        folder_badge,
        CornerRadius::same(3),
        Color32::from_rgb(0x1F, 0x1C, 0x2D),
    );
    painter.rect_stroke(
        folder_badge,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Pos2::new(folder_badge.left() + 9.0, folder_badge.center().y),
        8.0,
        palette::text_dim(),
        Icon::Folder,
    );
    painter.galley(
        Pos2::new(folder_badge.left() + 17.0, folder_badge.top() + 3.0),
        folder,
        palette::text_muted(),
    );

    // Language badge on the top-left.
    let language = elided(
        ui,
        file.language.name(),
        FontId::proportional((11.0 * zoom).clamp(8.0, 12.0)),
        language_color,
        (inner_width - folder_badge_width - 10.0).max(8.0),
    );
    let language_badge = Rect::from_min_size(
        Pos2::new(left, top - 1.0),
        Vec2::new(language.size().x + 10.0, language.size().y + 4.0),
    );
    painter.rect_filled(
        language_badge,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(
            language_color.r(),
            language_color.g(),
            language_color.b(),
            34,
        ),
    );
    painter.galley(
        Pos2::new(language_badge.left() + 5.0, top + 1.0),
        language,
        language_color,
    );

    // Bottom line: lines and size, both grouped with `fmt_num`.
    let detail = elided(
        ui,
        &tile_detail(file),
        FontId::proportional((11.5 * zoom).clamp(8.0, 12.5)),
        palette::text_muted(),
        inner_width,
    );
    let detail_top = rect.bottom() - pad - detail.size().y;
    painter.galley(
        Pos2::new(left, detail_top),
        detail,
        palette::text_muted(),
    );

    // Crisp, visually bold file name between the two rows.
    let name = elided(
        ui,
        &file.name,
        FontId::proportional((15.5 * zoom).clamp(9.0, 16.5)),
        palette::text(),
        inner_width,
    );
    let top_row_bottom = (top + language_badge.height()).min(detail_top);
    let name_top = (top_row_bottom + detail_top) * 0.5 - name.size().y * 0.5;
    let name_left = left;
    painter.galley(Pos2::new(name_left, name_top), name.clone(), palette::text());
    painter.galley(
        Pos2::new(name_left + 0.6_f32, name_top),
        name,
        palette::text(),
    );
}

/// Immediate parent folder name shown in a tile badge.
fn parent_folder_name(rel: &str) -> &str {
    let parent = rel.rsplit_once('/').map(|(parent, _)| parent).unwrap_or("");
    if parent.is_empty() {
        "root"
    } else {
        parent.rsplit('/').next().unwrap_or(parent)
    }
}

/// Bottom line of a tile: "lines · size", both grouped with `fmt_num`.
fn tile_detail(file: &FileEntry) -> String {
    format!(
        "{} lines  ·  {}",
        fmt_num(file.lines),
        fmt_bytes(file.bytes)
    )
}

/// Lays out a single elided line of text.
fn elided(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = None;
    ui.fonts(|fonts| fonts.layout_job(job))
}

/// Stable hash of the scanned file list and project root.
fn tree_signature(files: &[FileEntry], root: Option<&Path>) -> u64 {
    fn mix(hash: &mut u64, bytes: &[u8]) {
        for byte in bytes {
            *hash ^= u64::from(*byte);
            *hash = hash.wrapping_mul(0x100_0000_01b3);
        }
    }

    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, &(files.len() as u64).to_le_bytes());
    for file in files {
        mix(&mut hash, file.rel.as_bytes());
        mix(&mut hash, &[0]);
    }
    if let Some(root) = root {
        mix(&mut hash, root.to_string_lossy().as_bytes());
    }
    hash
}

/// Display name of the project root folder.
fn root_label(root: Option<&Path>) -> String {
    root.and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Project".to_string())
}

/// Case-insensitive ASCII substring search without allocating.
fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Reads a slice of every file and resolves local references into dependency edges.
fn scan_dependency_links(files: &[(String, PathBuf)]) -> Vec<(String, String)> {
    let rel_set: HashSet<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut by_stem: HashMap<&str, Vec<&str>> = HashMap::new();
    for (rel, _) in files {
        let name = rel.rsplit('/').next().unwrap_or(rel.as_str());
        by_name.entry(name).or_default().push(rel.as_str());
        if let Some((stem, _)) = name.rsplit_once('.') {
            by_stem.entry(stem).or_default().push(rel.as_str());
        }
    }

    let markers = ["mod ", "use ", "#include", "href=", "src="];
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();

    for (rel, path) in files {
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        let mut buffer = Vec::new();
        let mut reader = file.take(64 * 1024);
        if reader.read_to_end(&mut buffer).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&buffer);
        let parent = rel.rsplit_once('/').map(|(parent, _)| parent).unwrap_or("");

        for line in text.lines() {
            if !markers.iter().any(|marker| line.contains(*marker)) {
                continue;
            }
            for raw in line.split(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'))
            }) {
                let token = raw.trim_matches(|c: char| matches!(c, '.' | '-' | '_'));
                if token.is_empty() || token == "." || token == ".." {
                    continue;
                }
                if let Some(target) =
                    resolve_link(token, rel, parent, &rel_set, &by_name, &by_stem)
                {
                    if target != rel {
                        out.insert((rel.clone(), target.to_string()));
                    }
                }
            }
        }
    }

    out.into_iter().collect()
}

/// Resolves one reference token against the scanned project files.
fn resolve_link<'a>(
    token: &str,
    rel: &str,
    parent: &str,
    rel_set: &HashSet<&'a str>,
    by_name: &HashMap<&'a str, Vec<&'a str>>,
    by_stem: &HashMap<&'a str, Vec<&'a str>>,
) -> Option<&'a str> {
    let token = token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '<' | '>' | ';' | ',' | ')' | '(' | '}' | '{' | ']' | '['
        )
    });
    let token = token.strip_prefix("./").unwrap_or(token);
    let token = token.strip_prefix('/').unwrap_or(token);
    let token = token
        .split(|c: char| c == '?' || c == '#')
        .next()
        .unwrap_or(token);
    if token.is_empty() || token == "." || token == ".." {
        return None;
    }

    let mut candidates: Vec<String> = Vec::new();
    if !parent.is_empty() {
        candidates.push(format!("{parent}/{token}"));
    }
    candidates.push(token.to_string());

    let has_extension = token
        .rsplit('/')
        .next()
        .map_or(false, |name| name.contains('.'));
    if !has_extension {
        const EXTENSIONS: [&str; 18] = [
            "rs", "js", "ts", "tsx", "jsx", "py", "html", "css", "json", "h", "hpp", "c", "cpp",
            "cc", "md", "toml", "yaml", "yml",
        ];
        for extension in EXTENSIONS {
            if !parent.is_empty() {
                candidates.push(format!("{parent}/{token}.{extension}"));
            }
            candidates.push(format!("{token}.{extension}"));
        }
    }

    for candidate in &candidates {
        if let Some(found) = rel_set.get(candidate.as_str()).copied() {
            if found != rel {
                return Some(found);
            }
        }
    }
    if let Some(list) = by_name.get(token) {
        for found in list {
            if *found != rel {
                return Some(found);
            }
        }
    }
    if let Some(list) = by_stem.get(token) {
        for found in list {
            if *found != rel {
                return Some(found);
            }
        }
    }
    None
}


