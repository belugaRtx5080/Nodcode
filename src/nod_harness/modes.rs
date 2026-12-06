#![allow(dead_code)]

// Harness operating modes: Plan, Build and Goal.
//
// Plan mode is strictly read-only and returns analysis plus a step plan. Build
// mode may edit files. `/goal <objective>` creates an interactive checklist and
// drives its steps one at a time through `next_step` / `finish_step`.
use crate::modules::fmt_num::fmt_num;

use super::tool_engine::{self, FileBackup};

/// Harness mode selected in the chat header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Chat,
    Plan,
    Build,
    Goal,
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Chat
    }
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Chat => "Chat",
            Mode::Plan => "Plan",
            Mode::Build => "Build",
            Mode::Goal => "Goal",
        }
    }

    /// Only Build and Goal may mutate files.
    pub fn allows_writes(self) -> bool {
        matches!(self, Mode::Build | Mode::Goal)
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Mode::Chat => {
                "You are NodHarness, a friendly local coding assistant inside NodCode. Reply in clear conversational Markdown with short paragraphs, bullet lists, tables and fenced code blocks when useful. Never emit tool-call JSON, XML or schema instructions in this mode."
            }
            Mode::Plan => {
                "You are NodHarness in Plan mode. Analyze the project read-only, never edit files, and return a plain Markdown answer with a numbered implementation plan. Never emit tool-call JSON or XML."
            }
            Mode::Build => {
                "You are NodHarness in Build mode. You may create and edit project files directly. Keep changes minimal, explain each edit and verify the result."
            }
            Mode::Goal => {
                "You are NodHarness in Goal mode. Execute exactly one checklist step at a time, report the result, then wait for the next step."
            }
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "chat" => Some(Mode::Chat),
            "plan" => Some(Mode::Plan),
            "build" => Some(Mode::Build),
            "goal" => Some(Mode::Goal),
            _ => None,
        }
    }
}

/// Status of one checklist step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Running,
    Done,
    Failed,
}

impl StepStatus {
    pub fn label(self) -> &'static str {
        match self {
            StepStatus::Pending => "Pending",
            StepStatus::Running => "Running",
            StepStatus::Done => "Completed",
            StepStatus::Failed => "Failed",
        }
    }
}

/// One interactive goal step.
#[derive(Clone, Debug)]
pub struct PlanStep {
    pub title: String,
    pub detail: String,
    pub status: StepStatus,
    /// Project file the step edited most recently, shown as a pill.
    pub target: Option<String>,
    /// Lines added by the step's AI edits.
    pub added: u64,
    /// Lines removed by the step's AI edits.
    pub removed: u64,
    /// File snapshots captured while the step ran, newest last.
    pub edits: Vec<FileBackup>,
}

/// A goal turned into an ordered checklist.
#[derive(Clone, Debug)]
pub struct GoalPlan {
    pub objective: String,
    pub steps: Vec<PlanStep>,
    pub active: usize,
    /// Last step that was running, so late tool traces land on the right node.
    pub last_active: usize,
    pub completed: bool,
}

impl GoalPlan {
    pub fn new(objective: &str) -> Self {
        let objective = objective.trim().to_owned();
        let steps = vec![
            PlanStep {
                title: "Inspect project context".to_owned(),
                detail: format!("Map the files and constraints relevant to: {objective}"),
                status: StepStatus::Pending,
                target: None,
                added: 0,
                removed: 0,
                edits: Vec::new(),
            },
            PlanStep {
                title: "Draft the implementation plan".to_owned(),
                detail: "List the concrete edits, risks and validation commands.".to_owned(),
                status: StepStatus::Pending,
                target: None,
                added: 0,
                removed: 0,
                edits: Vec::new(),
            },
            PlanStep {
                title: "Execute code changes".to_owned(),
                detail: "Apply the plan through the file tools, one coherent change set.".to_owned(),
                status: StepStatus::Pending,
                target: None,
                added: 0,
                removed: 0,
                edits: Vec::new(),
            },
            PlanStep {
                title: "Verify and summarize".to_owned(),
                detail: "Build, inspect the diff and report the outcome of the objective.".to_owned(),
                status: StepStatus::Pending,
                target: None,
                added: 0,
                removed: 0,
                edits: Vec::new(),
            },
        ];
        Self {
            objective,
            steps,
            active: 0,
            last_active: 0,
            completed: false,
        }
    }

    pub fn progress(&self) -> (usize, usize) {
        let done = self
            .steps
            .iter()
            .filter(|step| step.status == StepStatus::Done)
            .count();
        (done, self.steps.len())
    }

    pub fn fraction(&self) -> f32 {
        let (done, total) = self.progress();
        if total == 0 {
            0.0
        } else {
            done as f32 / total as f32
        }
    }

    /// Marks the next pending or failed step as running and returns its prompt.
    pub fn next_step(&mut self) -> Option<StepPrompt> {
        let index = self
            .steps
            .iter()
            .position(|step| matches!(step.status, StepStatus::Pending | StepStatus::Failed))?;
        self.active = index;
        self.last_active = index;
        if let Some(step) = self.steps.get_mut(index) {
            step.status = StepStatus::Running;
        }
        let step = self.steps.get(index)?;
        let (_, total) = self.progress();
        let prompt = format!(
            "Objective: {}\nStep {} of {}: {}\n{}\nExecute only this step and report the result.",
            self.objective,
            fmt_num((index + 1) as u64),
            fmt_num(total as u64),
            step.title,
            step.detail
        );
        Some(StepPrompt {
            index,
            title: step.title.clone(),
            prompt,
        })
    }

    /// Records the outcome of the running step and advances on success.
    pub fn finish_step(&mut self, ok: bool) {
        self.last_active = self.active;
        if let Some(step) = self.steps.get_mut(self.active) {
            if step.status == StepStatus::Running {
                step.status = if ok {
                    StepStatus::Done
                } else {
                    StepStatus::Failed
                };
            }
        }
        if ok {
            self.active = self
                .steps
                .iter()
                .position(|step| step.status == StepStatus::Pending)
                .unwrap_or(self.steps.len());
        }
        self.completed = self
            .steps
            .iter()
            .all(|step| step.status == StepStatus::Done);
    }

    /// Attaches one captured file snapshot to the step that produced it.
    pub fn record_edit(
        &mut self,
        backup: FileBackup,
        target: String,
        added: u64,
        removed: u64,
    ) {
        let index = self
            .steps
            .iter()
            .position(|step| step.status == StepStatus::Running)
            .unwrap_or(self.last_active)
            .min(self.steps.len().saturating_sub(1));
        if let Some(step) = self.steps.get_mut(index) {
            step.target = Some(target);
            step.added = step.added.saturating_add(added);
            step.removed = step.removed.saturating_add(removed);
            if !step
                .edits
                .iter()
                .any(|edit| edit.path == backup.path && edit.timestamp == backup.timestamp)
            {
                step.edits.push(backup);
            }
        }
        self.last_active = index;
    }

    /// Rolls the goal back: drains every captured snapshot and resets the nodes.
    pub fn revert_goal(&mut self) -> Vec<FileBackup> {
        let mut backups = Vec::new();
        for step in self.steps.iter_mut().rev() {
            while let Some(edit) = step.edits.pop() {
                backups.push(edit);
            }
            step.status = StepStatus::Pending;
            step.target = None;
            step.added = 0;
            step.removed = 0;
        }
        self.active = 0;
        self.last_active = 0;
        self.completed = false;
        backups
    }
}

/// Prompt returned when a checklist step starts.
#[derive(Clone, Debug)]
pub struct StepPrompt {
    pub index: usize,
    pub title: String,
    pub prompt: String,
}

/// Result of processing one chat input.
#[derive(Clone, Debug)]
pub enum InputAction {
    Chat(String),
    Goal(GoalPlan),
    ModeChanged(Mode),
    Error(String),
}

/// Mode and goal state owned by the harness.
pub struct ModeEngine {
    pub mode: Mode,
    pub plan: Option<GoalPlan>,
}

impl Default for ModeEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeEngine {
    pub fn new() -> Self {
        Self {
            mode: Mode::Chat,
            plan: None,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Processes `/goal`, `/plan`, `/build` or plain chat text.
    pub fn handle_input(&mut self, input: &str) -> InputAction {
        let trimmed = input.trim();
        if let Some(rest) = trimmed.strip_prefix("/goal") {
            let boundary = rest.chars().next().map_or(true, |c| c.is_whitespace());
            if boundary {
                let objective = rest.trim();
                if objective.is_empty() {
                    return InputAction::Error("Usage: /goal <objective>".to_owned());
                }
                let plan = GoalPlan::new(objective);
                self.mode = Mode::Goal;
                self.plan = Some(plan.clone());
                return InputAction::Goal(plan);
            }
        }
        if trimmed.eq_ignore_ascii_case("/chat") {
            self.set_mode(Mode::Chat);
            return InputAction::ModeChanged(Mode::Chat);
        }
        if trimmed.eq_ignore_ascii_case("/plan") {
            self.set_mode(Mode::Plan);
            return InputAction::ModeChanged(Mode::Plan);
        }
        if trimmed.eq_ignore_ascii_case("/build") {
            self.set_mode(Mode::Build);
            return InputAction::ModeChanged(Mode::Build);
        }
        if trimmed.eq_ignore_ascii_case("/stop") {
            if let Some(plan) = self.plan.as_mut() {
                plan.finish_step(false);
            }
            return InputAction::ModeChanged(self.mode);
        }
        InputAction::Chat(trimmed.to_owned())
    }

    pub fn next_step(&mut self) -> Option<StepPrompt> {
        self.plan.as_mut()?.next_step()
    }

    pub fn finish_step(&mut self, ok: bool) {
        if let Some(plan) = self.plan.as_mut() {
            plan.finish_step(ok);
        }
    }

    /// Full system prompt for the active mode and goal.
    ///
    /// The file-tool schema is appended strictly for Build and Goal modes.
    /// Chat, Plan and casual questions keep a clean conversational prompt so
    /// small models such as `qwen3:1.7b` answer naturally without truncating.
    pub fn system_prompt(&self) -> String {
        let prompt = match self.mode {
            Mode::Goal => match self.plan.as_ref() {
                Some(plan) => format!(
                    "{}\nObjective: {}\nProgress: {} of {} steps.\nNever execute more than one checklist step per turn.",
                    Mode::Goal.instructions(),
                    plan.objective,
                    fmt_num(plan.progress().0 as u64),
                    fmt_num(plan.progress().1 as u64)
                ),
                None => format!(
                    "{}\nNo goal is active yet. Ask the user for `/goal <objective>`.",
                    Mode::Goal.instructions()
                ),
            },
            other => other.instructions().to_owned(),
        };
        if self.mode.allows_writes() {
            format!("{prompt}\n\n{}", tool_engine::tool_schema_prompt())
        } else {
            prompt
        }
    }
}
