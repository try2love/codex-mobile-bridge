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
  https://repo.maven.apache.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar \
  --output "$tools/zxing-core-3.5.3.jar"
printf '%s  %s\n' 8d8064c1636fdaef7189dd9055c7d59950a8940a12f2293956446ec3c109fd82 \
  "$tools/zxing-core-3.5.3.jar" | sha256sum --check
printf '%s\n' ca1349214a356cd7958651b2d5a0e1f3811a9c4b > "$tools/zxing.sha1"
rustup toolchain install 1.95.0 --profile minimal --target aarch64-linux-android
export RUSTUP_TOOLCHAIN=1.95.0
export CARGO_TARGET_DIR="$PWD/.tmp/native-ci/rust-target"
export BRIDGE_MOBILE_CLOUD_WORK="$PWD/.tmp/native-ci/cloud-build"
curl --fail --location --silent --show-error --retry 2 \
  https://raw.githubusercontent.com/rustls/rustls-platform-verifier/1aa691352a5e0c215210dfc9a3c2f2078639dc91/android-release-support/maven/org/rustls/rustls-platform-verifier/0.2.0/rustls-platform-verifier-0.2.0.aar \
  --output "$tools/rustls-platform-verifier.aar"
printf '%s  %s\n' aa021794230fbc2f0be355999e2cf67398dd563de066a2e17001ffbd0b69101b \
  "$tools/rustls-platform-verifier.aar" | sha256sum --check
kotlin_jars=("$ANDROID_HOME"/cmdline-tools/latest/lib/external/org/jetbrains/kotlin/kotlin-stdlib/*/kotlin-stdlib-*.jar)
test "${#kotlin_jars[@]}" = 1
test -f "${kotlin_jars[0]}"
python3 scripts/build-mobile-cloud-prototype.py android --ndk "$ANDROID_HOME/ndk/27.2.12479018" \
  --verifier-aar "$tools/rustls-platform-verifier.aar" --kotlin-jar "${kotlin_jars[0]}" \
  --output-dir .tmp/native-ci/cloud
export CMB_ANDROID_STORE_PASSWORD=ci-fixture-only
"$JAVA_HOME/bin/keytool" -genkeypair -keystore "$tools/ci-fixture.p12" \
  -storepass:env CMB_ANDROID_STORE_PASSWORD -keypass:env CMB_ANDROID_STORE_PASSWORD \
  -alias fixture -keyalg RSA -keysize 2048 -validity 2 -dname 'CN=CI Fixture'
python3 scripts/build-mobile-android.py --keystore "$tools/ci-fixture.p12" --isolated-preview \
  --cloud-libs .tmp/native-ci/cloud/android-libs --work-dir .tmp/native-ci/android-build --output-dir .tmp/native-ci/android
python3 scripts/check-artifact-privacy.py .tmp/native-ci/android --report .tmp/native-ci/privacy.json
