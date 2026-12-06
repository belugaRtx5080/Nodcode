#!/usr/bin/env bash
# Builds the NodCode 2.0 Android release for 64-bit ARM (ARMv8 / ARMv9).
#
# Requirements:
#   rustup target add aarch64-linux-android
#   cargo install cargo-ndk
#   ANDROID_NDK_HOME (or ANDROID_NDK_ROOT) pointing at an NDK r26+
#
# Usage:
#   ./android_platform/build_apk.sh
#   ABI=arm64-v8a PROFILE=release ./android_platform/build_apk.sh
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

ABI="${ABI:-arm64-v8a}"
PROFILE="${PROFILE:-release}"

if ! command -v cargo-ndk >/dev/null 2>&1; then
    echo "cargo-ndk is required: cargo install cargo-ndk" >&2
    exit 1
fi

if [[ -z "${ANDROID_NDK_HOME:-}" && -n "${ANDROID_NDK_ROOT:-}" ]]; then
    export ANDROID_NDK_HOME="${ANDROID_NDK_ROOT}"
fi

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "ANDROID_NDK_HOME must point at the Android NDK" >&2
    exit 1
fi

if [[ "${ABI}" != "arm64-v8a" ]]; then
    echo "NodCode 2.0 ships only 64-bit ARM builds (arm64-v8a)" >&2
    exit 1
fi

rustup target add aarch64-linux-android >/dev/null 2>&1 || true

# Rebuild the Rust `cdylib` for ARMv8 / ARMv9.
cargo ndk -t arm64-v8a build --release

LIB_DIR="android_platform/out/lib/arm64-v8a"
mkdir -p "${LIB_DIR}"
cp "target/aarch64-linux-android/release/libnodcode.so" "${LIB_DIR}/libnodcode.so"

# Package a minimal APK when the SDK build tools are available.
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
BUILD_TOOLS="${SDK}/build-tools"
if [[ -n "${SDK}" && -d "${BUILD_TOOLS}" ]]; then
    APK_DIR="android_platform/out/apk"
    rm -rf "${APK_DIR}"
    mkdir -p "${APK_DIR}"

    AAPT2="$(find "${BUILD_TOOLS}" -name aapt2 -type f | sort | tail -n 1)"
    ZIPALIGN="$(find "${BUILD_TOOLS}" -name zipalign -type f | sort | tail -n 1)"
    APKSIGNER="$(find "${BUILD_TOOLS}" -name apksigner -type f | sort | tail -n 1)"

    if [[ -n "${AAPT2}" ]]; then
        "${AAPT2}" link \
            -o "${APK_DIR}/nodcode-unsigned.apk" \
            -I "${SDK}/platforms/android-35/android.jar" \
            --manifest android_platform/AndroidManifest.xml \
            -A assets 2>/dev/null || true
        mkdir -p "${APK_DIR}/staging/lib/arm64-v8a"
        cp "${LIB_DIR}/libnodcode.so" "${APK_DIR}/staging/lib/arm64-v8a/libnodcode.so"
        (cd "${APK_DIR}/staging" && zip -q -r "../nodcode-unsigned.apk" lib)
        if [[ -n "${ZIPALIGN}" ]]; then
            "${ZIPALIGN}" -f 4 "${APK_DIR}/nodcode-unsigned.apk" "${APK_DIR}/nodcode-aligned.apk"
        fi
        if [[ -n "${APKSIGNER}" && -n "${NODCODE_KEYSTORE:-}" ]]; then
            "${APKSIGNER}" sign \
                --ks "${NODCODE_KEYSTORE}" \
                --ks-pass "pass:${NODCODE_KEYSTORE_PASSWORD:-}" \
                --out "${APK_DIR}/nodcode-release.apk" \
                "${APK_DIR}/nodcode-aligned.apk"
        fi
    fi

    echo "APK output: ${APK_DIR}"
fi

echo "Built arm64-v8a release library: ${LIB_DIR}/libnodcode.so"
