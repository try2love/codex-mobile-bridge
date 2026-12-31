"""Compile the optional reader shim against already downloaded, pinned libraries."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[3] / 'scripts'))
from build_dependencies import dependency, verify

HEADER = 'sherpa-onnx/c-api/c-api.h'
SHARED = ('libsherpa-onnx-c-api.so', 'libonnxruntime.so')


def copy(stream, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    with stream, target.open('wb') as out:
        shutil.copyfileobj(stream, out)


def apple(platform, deps, out):
    sdk = 'iphoneos' if platform == 'ios' else 'iphonesimulator'
    arch = 'ios-arm64' if platform == 'ios' else 'ios-arm64_x86_64-simulator'
    for name, kit, framework in [('ios', 'sherpa-onnx', 'SherpaOnnxC'), ('ios-ort', 'onnxruntime', 'onnxruntime')]:
        path = deps/(name+'.zip')
        verify('speech-'+name, path)
        with zipfile.ZipFile(path) as archive:
            prefix = f'{kit}.xcframework/{arch}/{framework}.framework/'
            if name == 'ios':
                copy(archive.open(prefix+'Headers/'+HEADER), out/HEADER)
            filename = out/f'lib{kit}.a'
            copy(archive.open(prefix+framework), filename)
            if platform == 'ios-sim':
                subprocess.run(['xcrun', 'lipo', str(filename), '-thin', 'arm64', '-output', str(filename)], check=True)
    target = 'arm64-apple-ios15.0' + ('' if platform == 'ios' else '-simulator')
    sdkpath = subprocess.check_output(['xcrun', '--sdk', sdk, '--show-sdk-path'], text=True).strip()
    return (['xcrun', '--sdk', sdk, 'clang', '-target', target, '-isysroot', sdkpath], ['xcrun', 'ar'])


def shared(platform, deps, out):
    path = deps/(platform+'.tar.bz2')
    verify('speech-'+platform, path)
    files = {'lib/'+name: name for name in SHARED}
    files['include/'+HEADER] = HEADER
    with tarfile.open(path, 'r:bz2') as archive:
        for entry in archive:
            name = entry.name.partition('/')[2]
            if name in files and entry.isfile():
                copy(archive.extractfile(entry), out/files.pop(name))
    if files:
        raise RuntimeError('Incomplete reader dependency: '+', '.join(files))
    suffix = 'aarch64_linux_android' if platform == 'android' else 'aarch64_unknown_linux_ohos'
    compiler = Path(os.environ['CC_'+suffix])
    if platform == 'android':
        # Use the runtime matching the prebuilt reader, independently of the
        # toolchain used for the app. An older NDK may lack required symbols.
        spec = dependency('speech-android-ndk')
        runtime = deps/'libc++_shared.so'
        if not runtime.is_file():
            archive = deps/'android-ndk.zip'
            verify('speech-android-ndk', archive)
            runtime = out/'unstripped'/runtime.name
            with zipfile.ZipFile(archive) as source:
                copy(source.open(spec['arm64Runtime']), runtime)
        if hashlib.sha256(runtime.read_bytes()).hexdigest() != spec['arm64Sha256']:
            raise ValueError('Android reader C++ runtime checksum mismatch')
        strip = compiler.parent/('llvm-strip.exe' if os.name == 'nt' else 'llvm-strip')
        subprocess.run([str(strip), '--strip-unneeded', '-o', str(out/runtime.name), str(runtime)], check=True)
    return ([str(compiler)], [os.environ['AR_'+suffix]])


def build(platform, out):
    out.mkdir(parents=True, exist_ok=True)
    deps = Path(os.environ['CMB_TTS_DEPS']).resolve()
    prepare = apple if platform in ('ios', 'ios-sim') else shared
    cc, ar = prepare(platform, deps, out)
    subprocess.run([*cc, '-std=c11', '-O2', '-fPIC', '-fvisibility=hidden', '-I'+str(out),
                    '-c', str(HERE/'synthesis.c'), '-o', str(out/'synthesis.o')], check=True)
    subprocess.run([*ar, 'rcs', str(out/'libcmb_tts.a'), str(out/'synthesis.o')], check=True)


if __name__ == '__main__':
    build(sys.argv[1], Path(sys.argv[2]).resolve())
