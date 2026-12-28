#!/usr/bin/env bash
# Ephemeral CI only: adapt preinstalled Linux tools to the existing APK builder.
set -euo pipefail
test "${GITHUB_ACTIONS:-}" = true
test "$(uname -s)" = Linux
tools=.tmp/mobile-tools
test ! -e "$tools"
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" "platforms;android-35" "build-tools;35.0.0" "ndk;27.2.12479018"
mkdir -p "$tools/jdk/ci/Contents" "$tools/sdk/platforms" "$tools/sdk/build-tools"
ln -s "$JAVA_HOME" "$tools/jdk/ci/Contents/Home"
ln -s "$ANDROID_HOME/platforms/android-35" "$tools/sdk/platforms/android-35"
ln -s "$ANDROID_HOME/build-tools/35.0.0" "$tools/sdk/build-tools/35.0.0"
curl --fail --location --silent --show-error --retry 4 --retry-delay 15 --retry-max-time 120 --max-time 60 \
  "$(cargo run --locked --quiet -p bridge-tools --bin build_dependencies -- url android-zxing)" \
  --output "$tools/zxing-core-3.5.3.jar"
cargo run --locked --quiet -p bridge-tools --bin build_dependencies -- verify android-zxing "$tools/zxing-core-3.5.3.jar"
rustup toolchain install 1.95.0 --profile minimal --target aarch64-linux-android
export RUSTUP_TOOLCHAIN=1.95.0
export CARGO_TARGET_DIR="$PWD/.tmp/native-ci/rust-target"
export BRIDGE_MOBILE_CLOUD_WORK="$PWD/.tmp/native-ci/cloud-build"
curl --fail --location --silent --show-error --retry 2 \
  "$(cargo run --locked --quiet -p bridge-tools --bin build_dependencies -- url android-platform-verifier)" \
  --output "$tools/rustls-platform-verifier.aar"
cargo run --locked --quiet -p bridge-tools --bin build_dependencies -- verify android-platform-verifier "$tools/rustls-platform-verifier.aar"
kotlin_jars=("$ANDROID_HOME"/cmdline-tools/latest/lib/external/org/jetbrains/kotlin/kotlin-stdlib/*/kotlin-stdlib-*.jar)
test "${#kotlin_jars[@]}" = 1
test -f "${kotlin_jars[0]}"
cargo run --locked -p bridge-tools --bin build-mobile-cloud-prototype -- android --ndk "$ANDROID_HOME/ndk/27.2.12479018" \
  --verifier-aar "$tools/rustls-platform-verifier.aar" --kotlin-jar "${kotlin_jars[0]}" \
  --output-dir .tmp/native-ci/cloud
export CMB_ANDROID_STORE_PASSWORD=ci-fixture-only
"$JAVA_HOME/bin/keytool" -genkeypair -keystore "$tools/ci-fixture.p12" \
  -storepass:env CMB_ANDROID_STORE_PASSWORD -keypass:env CMB_ANDROID_STORE_PASSWORD \
  -alias fixture -keyalg RSA -keysize 2048 -validity 2 -dname 'CN=CI Fixture'
cargo run --locked -p bridge-tools --bin build-mobile-android -- --keystore "$tools/ci-fixture.p12" --isolated-preview \
  --cloud-libs .tmp/native-ci/cloud/android-libs --work-dir .tmp/native-ci/android-build --output-dir .tmp/native-ci/android
cargo run --locked --quiet -p bridge-tools --bin check-artifact-privacy -- .tmp/native-ci/android --report .tmp/native-ci/privacy.json
