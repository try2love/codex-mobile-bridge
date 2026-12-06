#!/usr/bin/env python3
"""Build native cloud libraries with an existing Rust/Android/Xcode toolchain."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import shlex
import subprocess
import zipfile
from native_build_paths import append_rust_flags, build_environment as private_build_environment

ROOT = Path(__file__).resolve().parents[1]
CRATE = ROOT / 'mobile/shared/cloud'
AAR_SHA256 = 'aa021794230fbc2f0be355999e2cf67398dd563de066a2e17001ffbd0b69101b'
TARGETS = {'android': 'aarch64-linux-android', 'ios-sim': 'aarch64-apple-ios-sim', 'ios': 'aarch64-apple-ios', 'harmony': 'aarch64-unknown-linux-ohos'}


def build_environment(work, target):
    env = dict(os.environ)
    local = ROOT / '.local/tools/rust'
    if not shutil.which('cargo', path=env.get('PATH')) and (local / 'cargo/bin/cargo').is_file():
        env['PATH'] = str(local / 'cargo/bin') + os.pathsep + env.get('PATH', '')
        env.setdefault('CARGO_HOME', str(local / 'cargo'))
        env.setdefault('RUSTUP_HOME', str(local / 'rustup'))
    if not shutil.which('cargo', path=env.get('PATH')):
        raise RuntimeError('An existing Rust toolchain is required; no toolchain will be installed.')
    library = subprocess.check_output(['rustc', '--print', 'target-libdir', '--target', target], env=env, text=True).strip()
    sysroot = env.get('CMB_CLOUD_RUST_SYSROOT') if target.endswith('-ohos') else None
    if sysroot:
        library = str(Path(sysroot) / 'lib/rustlib' / target / 'lib')
        append_rust_flags(env, ['--sysroot=' + str(Path(sysroot).resolve())])
    if not Path(library).is_dir():
        raise RuntimeError('Rust target is not installed: ' + target + '. Install it explicitly before building.')
    target_dir = Path(env.get('CARGO_TARGET_DIR', work / 'target'))
    env['CARGO_TARGET_DIR'] = str(target_dir if target_dir.is_absolute() else ROOT / target_dir)
    if target.endswith(('apple-ios', 'apple-ios-sim')):
        env.setdefault('IPHONEOS_DEPLOYMENT_TARGET', '15.0')
    return private_build_environment(env, ROOT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('platform', choices=TARGETS)
    parser.add_argument('--output-dir', type=Path, default=ROOT / 'dist/mobile-cloud')
    parser.add_argument('--debug', action='store_true')
    parser.add_argument('--ndk', type=Path, default=os.environ.get('ANDROID_NDK_HOME'))
    parser.add_argument('--verifier-aar', type=Path, default=os.environ.get('CMB_CLOUD_VERIFIER_AAR'))
    parser.add_argument('--kotlin-jar', type=Path, default=os.environ.get('CMB_CLOUD_KOTLIN_JAR'))
    parser.add_argument('--ohos-native', type=Path, default=os.environ.get('CMB_CLOUD_OHOS_NATIVE'))
    args = parser.parse_args()
    target = TARGETS[args.platform]
    out = args.output_dir.resolve()
    work = Path(os.environ.get('BRIDGE_MOBILE_CLOUD_WORK', ROOT / '.tmp/mobile-cloud-build')).resolve()
    env = build_environment(work, target)
    if args.platform == 'harmony':
        if not args.ohos_native or not (args.ohos_native / 'llvm/bin/clang').is_file():
            parser.error('Harmony requires an existing OHOS native SDK via --ohos-native.')
        sdk = args.ohos_native.resolve()
        env['PATH'] = str(sdk / 'build-tools/cmake/bin') + os.pathsep + env.get('PATH', '')
        work.mkdir(parents=True, exist_ok=True)
        compiler = work / 'ohos-clang'
        compiler.write_text('#!/bin/sh\nexec ' + shlex.quote(str(sdk / 'llvm/bin/clang')) +
                            ' --target=aarch64-linux-ohos --sysroot=' + shlex.quote(str(sdk / 'sysroot')) + ' "$@"\n')
        compiler.chmod(0o755)
        env.update(CC_aarch64_unknown_linux_ohos=str(compiler),
                   AR_aarch64_unknown_linux_ohos=str(sdk / 'llvm/bin/llvm-ar'),
                   CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER=str(compiler))
    if args.platform == 'android':
        if not args.ndk or not args.verifier_aar or not args.kotlin_jar:
            parser.error('Android requires --ndk, --verifier-aar and --kotlin-jar, or their documented environment variables.')
        if hashlib.sha256(args.verifier_aar.read_bytes()).hexdigest() != AAR_SHA256:
            parser.error('TLS AAR does not match rustls-platform-verifier 0.2.0.')
        compilers = list(args.ndk.glob('toolchains/llvm/prebuilt/*/bin/aarch64-linux-android26-clang'))
        if len(compilers) != 1:
            parser.error('Expected one ARM64 compiler in the NDK.')
        cc = compilers[0].absolute()
        env.update(CC_aarch64_linux_android=str(cc), AR_aarch64_linux_android=str(cc.parent / 'llvm-ar'),
                   CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(cc))
    work.mkdir(parents=True, exist_ok=True)
    subprocess.run(['cargo', 'build', '--locked', *([] if args.debug else ['--release']),
                    '--manifest-path', str(CRATE / 'Cargo.toml'), '--target', target], cwd=ROOT, env=env, check=True)
    native = Path(env['CARGO_TARGET_DIR']) / target / ('debug' if args.debug else 'release')
    if args.platform != 'android':
        destination = out / target
        destination.mkdir(parents=True, exist_ok=True)
        shutil.copy2(native / 'libcmb_cloud.a', destination / 'libcmb_cloud.a')
        print(destination / 'libcmb_cloud.a')
        return
    libs = out / 'android-libs'
    arm = libs / 'arm64-v8a'
    arm.mkdir(parents=True, exist_ok=True)
    shutil.copy2(native / 'libcmb_cloud.so', arm / 'libcmb_cloud.so')
    subprocess.run([str(cc), '-shared', '-fPIC', *([] if args.debug else ['-O2', '-Wl,-s']), '-Wl,-z,max-page-size=16384', '-Wl,-soname,libcmb_cloud_android.so',
                    str(CRATE / 'android/native.c'), '-L' + str(arm), '-lcmb_cloud', '-o', str(arm / 'libcmb_cloud_android.so')], check=True)
    with zipfile.ZipFile(args.verifier_aar) as archive:
        (libs / 'verifier.jar').write_bytes(archive.read('classes.jar'))
    shutil.copy2(args.kotlin_jar, libs / 'kotlin-stdlib.jar')
    print(libs)


if __name__ == '__main__':
    main()
