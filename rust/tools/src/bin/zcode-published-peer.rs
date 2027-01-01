//! Real native Mac peers and release hook; fixture Ed25519 key, no real client/config.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const PRODUCT_BASE: &str = "io.github.try2love.codexmobilebridge";
const BROKER_REL: &str = "Contents/Resources/gateway/codex-mobile-gateway";
const STARTER_BIN_REL: &str =
    "Contents/Helpers/CMBZCodePipeStarter.app/Contents/MacOS/CMBZCodePipeStarter";
const MANIFEST_REL: &str = "Contents/Resources/zcode-pipe-identity.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Product {
    Production,
    Test,
}

impl Product {
    fn parse(args: &[String]) -> Result<Option<Self>> {
        let usage = "Usage: zcode-published-peer [--product production|test]";
        match args {
            [] => Ok(Some(Self::Production)),
            [flag] if matches!(flag.as_str(), "-h" | "--help") => {
                println!("{usage}");
                Ok(None)
            }
            [flag, value] if flag == "--product" => match value.as_str() {
                "production" => Ok(Some(Self::Production)),
                "test" => Ok(Some(Self::Test)),
                _ => bail!("{usage}"),
            },
            _ => bail!("{usage}"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Test => "test",
        }
    }

    fn identifier(self) -> String {
        match self {
            Self::Production => PRODUCT_BASE.to_owned(),
            Self::Test => format!("{PRODUCT_BASE}.test"),
        }
    }

    fn version(self) -> &'static str {
        match self {
            Self::Production => "2.2.0",
            Self::Test => "2.2.0-test.fixture",
        }
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn render_app_plist(product_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>Bridge</string>
	<key>CFBundleIdentifier</key>
	<string>{product_id}</string>
	<key>CFBundleName</key>
	<string>Bridge</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleVersion</key>
	<string>1</string>
</dict>
</plist>
"#
    )
}

fn generate_ed25519_keypair() -> Result<(String, String)> {
    let out = Command::new("node")
        .args([
            "-e",
            r#"const crypto=require('node:crypto');
const {publicKey,privateKey}=crypto.generateKeyPairSync('ed25519');
console.log(JSON.stringify({
  privatePem:privateKey.export({type:'pkcs8',format:'pem'}),
  publicPem:publicKey.export({type:'spki',format:'pem'}),
}));"#,
        ])
        .output()
        .context("cannot run node to generate Ed25519 fixture keypair")?;
    ensure!(
        out.status.success(),
        "node keypair generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout)?;
    let priv_pem = parsed["privatePem"]
        .as_str()
        .context("missing privatePem")?
        .to_owned();
    let pub_pem = parsed["publicPem"]
        .as_str()
        .context("missing publicPem")?
        .to_owned();
    Ok((priv_pem, pub_pem))
}

fn verify_ed25519_envelope(envelope_bytes: &[u8], public_pem: &str) -> Result<Value> {
    ensure!(
        envelope_bytes.len() <= 16384,
        "Invalid publisher proof size"
    );
    let envelope: Value = serde_json::from_slice(envelope_bytes)?;
    let payload_b64 = envelope["payload"]
        .as_str()
        .context("Missing publisher payload")?;
    let sig_b64 = envelope["signature"]
        .as_str()
        .context("Missing publisher signature")?;
    let payload_bytes = STANDARD.decode(payload_b64)?;
    ensure!(
        STANDARD.decode(sig_b64)?.len() == 64,
        "Invalid publisher signature length"
    );
    let status = Command::new("node")
        .args([
            "-e",
            r#"const crypto=require('node:crypto');
const [pub,msg,sig]=process.argv.slice(1);
const key=crypto.createPublicKey(Buffer.from(pub,'base64'));
if(key.asymmetricKeyType!=='ed25519'||!crypto.verify(null,Buffer.from(msg,'base64'),key,Buffer.from(sig,'base64')))process.exit(1);"#,
            "--",
            &STANDARD.encode(public_pem.as_bytes()),
            payload_b64,
            sig_b64,
        ])
        .status()
        .context("cannot run node Ed25519 verifier")?;
    ensure!(status.success(), "Ed25519 signature verification failed");
    Ok(serde_json::from_slice(&payload_bytes)?)
}

fn valid_cdhash_list(value: &Value) -> Option<Vec<String>> {
    let arr = value.as_array()?;
    if !(1..=2).contains(&arr.len()) {
        return None;
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str()?;
        if s.len() != 40
            || !s
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        out.push(s.to_owned());
    }
    Some(out)
}

fn validate_published_bundle(
    broker_image: &Path,
    running_cdhash_hex: Option<&str>,
    expected_product: Option<&str>,
    public_pem: &str,
    bundle_id_reader: impl FnOnce(&Path) -> Result<String>,
) -> Result<Value> {
    let canonical_broker = fs::canonicalize(broker_image)?;
    ensure!(
        canonical_broker == broker_image && broker_image.ends_with(BROKER_REL),
        "Unexpected broker layout"
    );
    let app = broker_image
        .ancestors()
        .nth(4)
        .context("Missing outer .app bundle")?;
    ensure!(
        app.extension().and_then(|s| s.to_str()) == Some("app") && fs::canonicalize(app)? == app,
        "Unexpected application path"
    );
    let proof_path = app.join(MANIFEST_REL);
    ensure!(
        fs::canonicalize(&proof_path)? == proof_path,
        "Invalid publisher proof path"
    );
    let record = verify_ed25519_envelope(&fs::read(&proof_path)?, public_pem)?;
    let bundle_id = bundle_id_reader(&app.join("Contents/Info.plist"))?;
    let version_json: Value = serde_json::from_slice(&fs::read(
        app.join("Contents/Resources/update-version.json"),
    )?)?;
    let product = record["product"].as_str().unwrap_or_default();
    let allowed = [PRODUCT_BASE.to_owned(), format!("{PRODUCT_BASE}.test")];
    ensure!(
        record["schema"] == 1
            && record["purpose"] == "cmb-zcode-local-components"
            && allowed.iter().any(|p| p == product)
            && product == bundle_id
            && expected_product.is_none_or(|exp| exp == product)
            && record["version"]
                .as_str()
                .is_some_and(|v| !v.is_empty() && Some(v) == version_json["version"].as_str()),
        "Publisher proof belongs to another product or version"
    );
    for (name, rel) in [("broker", BROKER_REL), ("starter", STARTER_BIN_REL)] {
        let comp = &record["components"][name];
        let hashes = valid_cdhash_list(&comp["cdhashes"]).context("Invalid component cdhashes")?;
        let file = app.join(rel);
        ensure!(
            fs::canonicalize(&file)? == file,
            "Component escaped the application"
        );
        let digest = hex::encode(Sha256::digest(fs::read(&file)?));
        ensure!(
            comp["sha256"].as_str() == Some(digest.as_str()) && !hashes.is_empty(),
            "Component does not match its publisher proof"
        );
    }
    if let Some(live_hex) = running_cdhash_hex {
        let broker_hashes = valid_cdhash_list(&record["components"]["broker"]["cdhashes"])
            .context("Invalid broker cdhashes")?;
        ensure!(
            broker_hashes.iter().any(|h| h == live_hex),
            "Running broker does not match its publisher proof"
        );
    }
    Ok(record)
}

fn build_hook_shim(real_repo_root: &Path) -> String {
    let real_root_json = serde_json::to_string(&real_repo_root.to_string_lossy()).unwrap();
    format!(
        r#"const cp=require('node:child_process');
const orig=cp.execFileSync;
cp.execFileSync=function(file,args,opts){{
  if(file==='cargo')return orig.call(this,file,args,{{...opts,cwd:{real_root_json}}});
  return orig.call(this,file,args,opts);
}};
const hook=require(process.argv[1]);
hook({{
  electronPlatformName:'darwin',
  appOutDir:process.argv[2],
  packager:{{
    appInfo:{{id:process.argv[3],productFilename:'Current',version:process.argv[4]}},
    platformSpecificBuildOptions:{{identity:'-'}},
  }},
}}).catch(e=>{{console.error(e.message);process.exitCode=1;}});
"#
    )
}

const NATIVE_MAC_PEER_OBJC: &str = r#"#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <dlfcn.h>
#include <errno.h>
#include <libproc.h>
#include <mach/message.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

struct cmb_uniqidinfo {
    uint8_t p_uuid[16];
    uint64_t p_uniqueid;
    uint64_t p_puniqueid;
    int32_t p_idversion;
    int32_t p_pidversion;
    uint64_t p_reserve2;
    uint64_t p_reserve3;
};

#ifndef PROC_PIDUNIQIDENTIFIERINFO
#define PROC_PIDUNIQIDENTIFIERINFO 17
#endif

static void die(const char *msg) {
    fprintf(stderr, "%s\n", msg);
    exit(1);
}

static NSString *hexData(NSData *data) {
    const uint8_t *bytes = (const uint8_t *)data.bytes;
    NSMutableString *out = [NSMutableString stringWithCapacity:data.length * 2];
    for (NSUInteger i = 0; i < data.length; i++) {
        [out appendFormat:@"%02x", bytes[i]];
    }
    return out;
}

static NSDictionary *procSnapshot(pid_t pid) {
    struct cmb_uniqidinfo before = {0}, after = {0};
    struct proc_bsdinfo bsd = {0};
    char pathbuf[PROC_PIDPATHINFO_MAXSIZE] = {0};
    if (proc_pidinfo(pid, PROC_PIDUNIQIDENTIFIERINFO, 0, &before, sizeof(before)) != sizeof(before))
        die("proc_pidinfo before failed");
    if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bsd, sizeof(bsd)) != sizeof(bsd))
        die("proc_pidinfo bsd failed");
    if (proc_pidpath(pid, pathbuf, sizeof(pathbuf)) <= 0)
        die("proc_pidpath failed");
    if (proc_pidinfo(pid, PROC_PIDUNIQIDENTIFIERINFO, 0, &after, sizeof(after)) != sizeof(after))
        die("proc_pidinfo after failed");
    if (before.p_uniqueid != after.p_uniqueid || before.p_idversion != after.p_idversion)
        die("process generation changed during snapshot");
    char resolved[PATH_MAX] = {0};
    if (!realpath(pathbuf, resolved))
        die("realpath proc image failed");
    return @{
        @"pid" : @(bsd.pbi_pid),
        @"uid" : @(bsd.pbi_uid),
        @"zombie" : @(bsd.pbi_status == 5),
        @"unique" : @(after.p_uniqueid),
        @"version" : @(after.p_idversion),
        @"startSec" : @(bsd.pbi_start_tvsec),
        @"startUsec" : @(bsd.pbi_start_tvusec),
        @"image" : [NSString stringWithUTF8String:resolved],
    };
}

static NSDictionary *verifyPublishedBundle(NSString *helperExe, NSString *pubKeyPath,
                                           NSString *brokerImage, NSString *cdhashHex,
                                           NSString *expectedProduct) {
    NSTask *task = [[NSTask alloc] init];
    task.executableURL = [NSURL fileURLWithPath:helperExe];
    NSMutableArray<NSString *> *args = [NSMutableArray arrayWithObjects:@"--internal-verify-bundle",
                                                                        pubKeyPath, brokerImage,
                                                                        cdhashHex, nil];
    if (expectedProduct)
        [args addObject:expectedProduct];
    task.arguments = args;
    NSPipe *outPipe = [NSPipe pipe], *errPipe = [NSPipe pipe];
    task.standardOutput = outPipe;
    task.standardError = errPipe;
    NSError *err = nil;
    if (![task launchAndReturnError:&err])
        die("failed to launch bundle verifier");
    [task waitUntilExit];
    if (task.terminationStatus != 0) {
        NSData *errData = [errPipe.fileHandleForReading readDataToEndOfFile];
        fwrite(errData.bytes, 1, errData.length, stderr);
        die("published bundle verification failed");
    }
    NSData *outData = [outPipe.fileHandleForReading readDataToEndOfFile];
    NSDictionary *record = [NSJSONSerialization JSONObjectWithData:outData options:0 error:nil];
    if (![record isKindOfClass:NSDictionary.class])
        die("invalid verifier JSON");
    return record;
}

static void verifyStarterBundle(NSString *helperExe, NSString *pubKeyPath, NSString *starterApp,
                                NSData *brokerHash, NSString *expectedProduct) {
    NSString *appRoot = starterApp.stringByDeletingLastPathComponent.stringByDeletingLastPathComponent
                            .stringByDeletingLastPathComponent;
    NSString *brokerImage =
        [appRoot stringByAppendingPathComponent:@"Contents/Resources/gateway/codex-mobile-gateway"];
    NSDictionary *published =
        verifyPublishedBundle(helperExe, pubKeyPath, brokerImage, hexData(brokerHash), expectedProduct);
    NSArray<NSString *> *hashes = published[@"components"][@"starter"][@"cdhashes"];
    if (![hashes isKindOfClass:NSArray.class] || hashes.count == 0)
        die("missing starter cdhashes");
    NSMutableArray<NSString *> *parts = [NSMutableArray array];
    for (NSString *h in hashes) {
        [parts addObject:[NSString stringWithFormat:@"cdhash H\"%@\"", h]];
    }
    NSString *clause = [NSString
        stringWithFormat:@"identifier \"io.github.try2love.codexmobilebridge.zcode-pipe-starter\" and (%@)",
                         [parts componentsJoinedByString:@" or "]];
    NSTask *cs = [[NSTask alloc] init];
    cs.executableURL = [NSURL fileURLWithPath:@"/usr/bin/codesign"];
    cs.arguments = @[ @"--verify", @"--strict", [@"-R=" stringByAppendingString:clause], starterApp ];
    cs.standardOutput = [NSPipe pipe];
    cs.standardError = [NSPipe pipe];
    if (![cs launchAndReturnError:nil])
        die("codesign launch failed");
    [cs waitUntilExit];
    if (cs.terminationStatus != 0)
        die("Invalid private ZCode starter signature");
    NSDictionary *info = [NSDictionary
        dictionaryWithContentsOfFile:[starterApp stringByAppendingPathComponent:@"Contents/Info.plist"]];
    NSArray *allowed = info[@"CMBGatewayBrokerCDHashes"];
    if (![info[@"CFBundleIdentifier"]
            isEqualToString:@"io.github.try2love.codexmobilebridge.zcode-pipe-starter"] ||
        ![allowed isKindOfClass:NSArray.class] || ![allowed containsObject:brokerHash]) {
        die("ZCode starter does not authorize this gateway build");
    }
    SecRequirementRef req = NULL;
    if (SecRequirementCreateWithString((__bridge CFStringRef)clause, kSecCSDefaultFlags, &req) !=
            errSecSuccess ||
        !req)
        die("Invalid ZCode starter requirement");
    CFRelease(req);
}

static NSDictionary *selfIdentity(NSString *helperExe, NSString *pubKeyPath,
                                  SecRequirementRef *outReq, NSData **outHash) {
    char rawSelf[PATH_MAX] = {0}, resolvedSelf[PATH_MAX] = {0};
    uint32_t size = sizeof(rawSelf);
    if (_NSGetExecutablePath(rawSelf, &size) != 0 || !realpath(rawSelf, resolvedSelf))
        die("cannot resolve self executable");
    NSString *selfImage = [NSString stringWithUTF8String:resolvedSelf];
    if (![selfImage.lastPathComponent isEqualToString:@"codex-mobile-gateway"])
        die("Private ZCode service requires a packaged gateway");
    SecCodeRef selfCode = NULL;
    SecStaticCodeRef staticCode = NULL;
    CFDictionaryRef info = NULL;
    if (SecCodeCopySelf(kSecCSDefaultFlags, &selfCode) != errSecSuccess ||
        SecCodeCheckValidity(selfCode, kSecCSDefaultFlags, NULL) != errSecSuccess ||
        SecCodeCopyStaticCode(selfCode, kSecCSDefaultFlags, &staticCode) != errSecSuccess ||
        SecCodeCopySigningInformation(staticCode, kSecCSSigningInformation, &info) != errSecSuccess ||
        SecCodeCopyDesignatedRequirement(staticCode, kSecCSDefaultFlags, outReq) != errSecSuccess)
        die("Gateway must have a valid code signature");
    NSDictionary *dict = CFBridgingRelease(info);
    NSData *cdhash = dict[(__bridge NSString *)kSecCodeInfoUnique];
    if (![cdhash isKindOfClass:NSData.class])
        die("Missing self CDHash");
    *outHash = cdhash;
    NSDictionary *published =
        verifyPublishedBundle(helperExe, pubKeyPath, selfImage, hexData(cdhash), nil);
    NSString *appRoot = selfImage.stringByDeletingLastPathComponent.stringByDeletingLastPathComponent
                            .stringByDeletingLastPathComponent.stringByDeletingLastPathComponent;
    verifyStarterBundle(
        helperExe, pubKeyPath,
        [appRoot stringByAppendingPathComponent:@"Contents/Helpers/CMBZCodePipeStarter.app"],
        cdhash, published[@"product"]);
    CFRelease(staticCode);
    CFRelease(selfCode);
    return @{@"image" : selfImage, @"product" : published[@"product"]};
}

static BOOL requirePeer(int sock, pid_t expectedPid, NSDictionary *selfMeta,
                        SecRequirementRef selfReq, NSString *helperExe, NSString *pubKeyPath,
                        BOOL allowRelocated) {
    audit_token_t token;
    socklen_t len = sizeof(token);
    if (getsockopt(sock, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &len) != 0 || len != sizeof(token))
        die("LOCAL_PEERTOKEN failed");
    uint32_t words[8];
    memcpy(words, &token, sizeof(words));
    if (expectedPid < 1 || words[1] != (uint32_t)getuid() || words[5] != (uint32_t)expectedPid)
        die("Wrong gateway user or process");
    NSDictionary *before = procSnapshot(expectedPid);
    NSString *selfImage = selfMeta[@"image"];
    NSString *peerImage = before[@"image"];
    if ((![peerImage isEqualToString:selfImage] && !allowRelocated) ||
        [before[@"uid"] unsignedIntValue] != (uint32_t)getuid() ||
        [before[@"zombie"] boolValue] ||
        [before[@"version"] intValue] != (int32_t)words[7]) {
        die("Wrong gateway executable or process generation");
    }
    NSDictionary *attrs = @{
        (__bridge NSString *)kSecGuestAttributeAudit :
            [NSData dataWithBytes:&token length:sizeof(token)]
    };
    SecCodeRef guest = NULL;
    if (SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attrs, kSecCSDefaultFlags,
                                       &guest) != errSecSuccess)
        die("SecCodeCopyGuestWithAttributes failed");
    if (SecCodeCheckValidity(guest, kSecCSDefaultFlags, selfReq) != errSecSuccess) {
        if (SecCodeCheckValidity(guest, kSecCSDefaultFlags, NULL) != errSecSuccess)
            die("Gateway guest signature invalid");
        SecStaticCodeRef guestStatic = NULL;
        CFDictionaryRef guestInfo = NULL;
        if (SecCodeCopyStaticCode(guest, kSecCSDefaultFlags, &guestStatic) != errSecSuccess ||
            SecCodeCopySigningInformation(guestStatic, kSecCSSigningInformation, &guestInfo) !=
                errSecSuccess)
            die("SecCodeCopySigningInformation guest failed");
        NSDictionary *gdict = CFBridgingRelease(guestInfo);
        NSData *gHash = gdict[(__bridge NSString *)kSecCodeInfoUnique];
        verifyPublishedBundle(helperExe, pubKeyPath, peerImage, hexData(gHash),
                              selfMeta[@"product"]);
        CFRelease(guestStatic);
    }
    BOOL relocated = NO;
    if (![peerImage isEqualToString:selfImage]) {
        SecStaticCodeRef guestStatic = NULL;
        CFDictionaryRef guestInfo = NULL;
        if (SecCodeCopyStaticCode(guest, kSecCSDefaultFlags, &guestStatic) != errSecSuccess ||
            SecCodeCopySigningInformation(guestStatic, kSecCSSigningInformation, &guestInfo) !=
                errSecSuccess)
            die("SecCodeCopySigningInformation relocated failed");
        NSDictionary *gdict = CFBridgingRelease(guestInfo);
        NSData *gHash = gdict[(__bridge NSString *)kSecCodeInfoUnique];
        NSString *prevApp =
            peerImage.stringByDeletingLastPathComponent.stringByDeletingLastPathComponent
                .stringByDeletingLastPathComponent.stringByDeletingLastPathComponent;
        verifyPublishedBundle(helperExe, pubKeyPath, peerImage, hexData(gHash),
                              selfMeta[@"product"]);
        verifyStarterBundle(
            helperExe, pubKeyPath,
            [prevApp stringByAppendingPathComponent:@"Contents/Helpers/CMBZCodePipeStarter.app"],
            gHash, selfMeta[@"product"]);
        CFRelease(guestStatic);
        relocated = YES;
    }
    CFRelease(guest);
    NSDictionary *after = procSnapshot(expectedPid);
    if (![after isEqualToDictionary:before])
        die("Gateway process changed");
    return relocated;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc < 5)
            die("usage: codex-mobile-gateway <server|client> <helper> <pubkey> <socket> [pid]");
        NSString *mode = [NSString stringWithUTF8String:argv[1]];
        NSString *helperExe = [NSString stringWithUTF8String:argv[2]];
        NSString *pubKey = [NSString stringWithUTF8String:argv[3]];
        const char *endpoint = argv[4];
        SecRequirementRef selfReq = NULL;
        NSData *selfHash = nil;
        NSDictionary *selfMeta = selfIdentity(helperExe, pubKey, &selfReq, &selfHash);

        struct sockaddr_un addr = {0};
        addr.sun_family = AF_UNIX;
        if (strlen(endpoint) >= sizeof(addr.sun_path))
            die("socket path too long");
        strncpy(addr.sun_path, endpoint, sizeof(addr.sun_path) - 1);
        addr.sun_len = SUN_LEN(&addr);

        if ([mode isEqualToString:@"server"]) {
            int srv = socket(AF_UNIX, SOCK_STREAM, 0);
            if (srv < 0 || bind(srv, (struct sockaddr *)&addr, addr.sun_len) != 0 ||
                listen(srv, 1) != 0)
                die("server bind/listen failed");
            printf("ready\n");
            fflush(stdout);
            int ch = accept(srv, NULL, NULL);
            if (ch < 0)
                die("accept failed");
            struct timeval tv = {.tv_sec = 8, .tv_usec = 0};
            setsockopt(ch, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
            setsockopt(ch, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
            char buf[33] = {0};
            ssize_t n = recv(ch, buf, 32, 0);
            if (n <= 0)
                die("server recv pid failed");
            pid_t clientPid = (pid_t)atoi(buf);
            requirePeer(ch, clientPid, selfMeta, selfReq, helperExe, pubKey, NO);
            if (send(ch, "ok", 2, 0) != 2)
                die("server send ok failed");
            close(ch);
            close(srv);
        } else if ([mode isEqualToString:@"client"]) {
            if (argc < 6)
                die("client requires server pid");
            pid_t serverPid = (pid_t)atoi(argv[5]);
            int ch = socket(AF_UNIX, SOCK_STREAM, 0);
            struct timeval tv = {.tv_sec = 8, .tv_usec = 0};
            setsockopt(ch, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
            setsockopt(ch, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
            if (ch < 0 || connect(ch, (struct sockaddr *)&addr, addr.sun_len) != 0)
                die("client connect failed");
            BOOL moved = requirePeer(ch, serverPid, selfMeta, selfReq, helperExe, pubKey, YES);
            char pidBuf[32];
            int len = snprintf(pidBuf, sizeof(pidBuf), "%d", (int)getpid());
            if (send(ch, pidBuf, (size_t)len, 0) != len)
                die("client send pid failed");
            char reply[3] = {0};
            if (recv(ch, reply, 2, 0) != 2 || memcmp(reply, "ok", 2) != 0)
                die("client did not receive ok");
            printf("{\"mutualAuthentication\":true,\"relocatedHolderVerified\":%s}\n",
                   moved ? "true" : "false");
            close(ch);
        } else {
            die("invalid mode");
        }
        if (selfReq)
            CFRelease(selfReq);
        return 0;
    }
}
"#;

fn plutil_bundle_id(plist: &Path) -> Result<String> {
    let out = Command::new("/usr/bin/plutil")
        .args([
            "-extract",
            "CFBundleIdentifier",
            "raw",
            "-expect",
            "string",
            "-o",
            "-",
            "--",
        ])
        .arg(plist)
        .output()
        .context("cannot execute /usr/bin/plutil")?;
    ensure!(
        out.status.success(),
        "plutil failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn run_macos_acceptance(selected: Product) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "This native acceptance requires macOS"
    );
    let source = fs::canonicalize(repo_root())?;
    let tmp_base = source.join(".tmp");
    fs::create_dir_all(&tmp_base)?;
    let workspace = tempfile::Builder::new()
        .prefix("zcode-published-peer-")
        .tempdir_in(&tmp_base)?;
    let root = fs::canonicalize(workspace.path())?;

    let probe_src = root.join("probe.m");
    fs::write(&probe_src, NATIVE_MAC_PEER_OBJC)?;
    let dist_gateway = root.join("dist/codex-mobile-gateway");
    fs::create_dir_all(&dist_gateway)?;
    let built_broker = dist_gateway.join("codex-mobile-gateway");
    let clang = Command::new("/usr/bin/clang")
        .args([
            "-fobjc-arc",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Os",
            "-framework",
            "Foundation",
            "-framework",
            "Security",
        ])
        .arg(&probe_src)
        .arg("-o")
        .arg(&built_broker)
        .status()
        .context("cannot compile native macOS peer fixture")?;
    ensure!(clang.success(), "clang failed compiling probe.m");

    let fixture = root.join("hook-source");
    for relative in [
        "scripts/sign-zcode-launcher.cjs",
        "bridge/platforms/macos/zcode-pipe-starter.m",
    ] {
        let dest = fixture.join(relative);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(source.join(relative), dest)?;
    }

    let (private_pem, public_pem) = generate_ed25519_keypair()?;
    let pub_file = fixture.join("desktop/features/updates/update-public-key.pem");
    fs::create_dir_all(pub_file.parent().unwrap())?;
    fs::write(&pub_file, &public_pem)?;

    let product = selected.identifier();
    let version = selected.version();
    let app = root.join("Current.app");
    let previous = root.join("Previous.app");
    let socket_name = "test.sock";

    fs::create_dir_all(app.join("Contents/Resources/gateway"))?;
    fs::copy(
        &built_broker,
        app.join("Contents/Resources/gateway/codex-mobile-gateway"),
    )?;
    fs::create_dir_all(app.join("Contents/MacOS"))?;
    fs::copy("/usr/bin/true", app.join("Contents/MacOS/Bridge"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            app.join("Contents/MacOS/Bridge"),
            fs::Permissions::from_mode(0o755),
        )?;
        fs::set_permissions(
            app.join("Contents/Resources/gateway/codex-mobile-gateway"),
            fs::Permissions::from_mode(0o755),
        )?;
    }
    fs::write(app.join("Contents/Info.plist"), render_app_plist(&product))?;
    fs::write(
        app.join("Contents/Resources/update-version.json"),
        json!({"version": version}).to_string(),
    )?;

    let node_shim = build_hook_shim(&source);
    let finish = || -> Result<()> {
        let out = Command::new("node")
            .arg("-e")
            .arg(&node_shim)
            .arg(fixture.join("scripts/sign-zcode-launcher.cjs"))
            .arg(&root)
            .arg(&product)
            .arg(version)
            .env("CMB_UPDATE_SIGNING_KEY", &private_pem)
            .output()
            .context("cannot run sign-zcode-launcher.cjs")?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(())
    };

    let self_exe = fs::canonicalize(env::current_exe()?)?;
    finish()?;

    for relocate in [false, true] {
        let endpoint = root.join(socket_name);
        let _ = fs::remove_file(&endpoint);
        let exe = app.join(BROKER_REL);
        let mut server = Command::new(&exe)
            .arg("server")
            .arg(&self_exe)
            .arg(&pub_file)
            .arg(socket_name)
            .current_dir(&root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("cannot spawn published server peer")?;

        let probe_res = (|| -> Result<()> {
            let mut line = String::new();
            {
                let stdout = server.stdout.as_mut().context("missing server stdout")?;
                BufReader::new(stdout).read_line(&mut line)?;
            }
            if line.trim() != "ready" {
                let status = server.wait().ok();
                let mut err_buf = String::new();
                if let Some(mut stderr) = server.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err_buf);
                }
                bail!("server failed ({status:?}): {err_buf}");
            }
            let server_pid = server.id();

            if relocate {
                if previous.exists() {
                    fs::remove_dir_all(&previous)?;
                }
                fs::rename(&app, &previous)?;
                let ditto = Command::new("/usr/bin/ditto")
                    .arg(&previous)
                    .arg(&app)
                    .status()?;
                ensure!(ditto.success(), "ditto copy Current.app failed");
                fs::remove_dir_all(app.join("Contents/Helpers"))?;
                fs::remove_file(app.join(MANIFEST_REL))?;
                let cs = Command::new("/usr/bin/codesign")
                    .args([
                        "--force",
                        "--sign",
                        "-",
                        "--identifier",
                        "codex-mobile-gateway",
                        "--options",
                        "kill",
                    ])
                    .arg(&exe)
                    .output()?;
                ensure!(
                    cs.status.success(),
                    "codesign relocated broker failed: {}",
                    String::from_utf8_lossy(&cs.stderr)
                );
                finish()?;
            }

            let client = Command::new(&exe)
                .arg("client")
                .arg(&self_exe)
                .arg(&pub_file)
                .arg(socket_name)
                .arg(server_pid.to_string())
                .current_dir(&root)
                .output()
                .context("cannot run published client peer")?;
            ensure!(
                client.status.success(),
                "client failed: {}",
                String::from_utf8_lossy(&client.stderr)
            );
            let output: Value = serde_json::from_slice(&client.stdout)?;
            ensure!(
                output["mutualAuthentication"] == Value::Bool(true)
                    && output["relocatedHolderVerified"] == Value::Bool(relocate),
                "unexpected client result: {output}"
            );
            let srv_out = server.wait_with_output()?;
            ensure!(
                srv_out.status.success(),
                "server exited non-zero: {}",
                String::from_utf8_lossy(&srv_out.stderr)
            );
            println!(
                "{}",
                json!({
                    "relocation": relocate,
                    "mutualAuthentication": true,
                    "relocatedHolderVerified": relocate,
                })
            );
            Ok(())
        })();

        let _ = fs::remove_file(&endpoint);
        probe_res?;
    }

    println!(
        "PASS published {} peers, native launcher, and different-build handoff",
        selected.label()
    );
    Ok(())
}

fn main() -> Result<()> {
    let raw: Vec<String> = env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("--internal-verify-bundle") {
        ensure!(
            matches!(raw.len(), 4 | 5),
            "usage: --internal-verify-bundle <pubkey> <broker_image> <cdhash> [expected_product]"
        );
        let pub_pem = fs::read_to_string(&raw[1])?;
        let record = validate_published_bundle(
            Path::new(&raw[2]),
            Some(&raw[3]),
            raw.get(4).map(String::as_str),
            &pub_pem,
            plutil_bundle_id,
        )?;
        println!("{}", serde_json::to_string(&record)?);
        return Ok(());
    }

    let Some(product) = Product::parse(&raw)? else {
        return Ok(());
    };
    run_macos_acceptance(product)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_product_variants_and_rejects_unknown_flags() {
        assert_eq!(Product::parse(&[]).unwrap(), Some(Product::Production));
        assert_eq!(
            Product::parse(&["--product".into(), "production".into()]).unwrap(),
            Some(Product::Production)
        );
        assert_eq!(
            Product::parse(&["--product".into(), "test".into()]).unwrap(),
            Some(Product::Test)
        );
        assert_eq!(Product::Test.identifier(), format!("{PRODUCT_BASE}.test"));
        assert_eq!(Product::Test.version(), "2.2.0-test.fixture");
        assert!(Product::parse(&["--product".into(), "staging".into()]).is_err());
        assert!(Product::parse(&["--unknown".into()]).is_err());
    }

    #[test]
    fn non_macos_platform_guard_fails_closed() {
        if !cfg!(target_os = "macos") {
            let err = run_macos_acceptance(Product::Production).unwrap_err();
            assert!(err.to_string().contains("requires macOS"));
        }
    }

    #[test]
    fn validates_signed_published_bundle_and_rejects_tampering_with_real_hook_authorize()
    -> Result<()> {
        let root = repo_root();
        let tmp_base = root.join(".tmp");
        fs::create_dir_all(&tmp_base)?;
        let temp = tempfile::tempdir_in(&tmp_base)?;
        let work = fs::canonicalize(temp.path())?;

        let app = work.join("Current.app");
        let broker = app.join(BROKER_REL);
        let starter = app.join(STARTER_BIN_REL);
        fs::create_dir_all(broker.parent().unwrap())?;
        fs::create_dir_all(starter.parent().unwrap())?;
        fs::write(&broker, b"signed-broker-macho")?;
        fs::write(&starter, b"signed-starter-macho")?;
        fs::write(
            app.join("Contents/Info.plist"),
            render_app_plist(&Product::Test.identifier()),
        )?;
        fs::write(
            app.join("Contents/Resources/update-version.json"),
            json!({"version": Product::Test.version()}).to_string(),
        )?;

        let (private_pem, public_pem) = generate_ed25519_keypair()?;
        let broker_cd = "a".repeat(40);
        let starter_cd = "b".repeat(40);
        let record = json!({
            "schema": 1,
            "purpose": "cmb-zcode-local-components",
            "product": Product::Test.identifier(),
            "version": Product::Test.version(),
            "components": {
                "broker": {
                    "sha256": hex::encode(Sha256::digest(fs::read(&broker)?)),
                    "cdhashes": [broker_cd],
                },
                "starter": {
                    "sha256": hex::encode(Sha256::digest(fs::read(&starter)?)),
                    "cdhashes": [starter_cd],
                }
            }
        });

        let hook_path = root.join("scripts/sign-zcode-launcher.cjs");
        let auth_out = Command::new("node")
            .args([
                "-e",
                r#"const {authorize}=require(process.argv[1]);
process.stdout.write(authorize(JSON.parse(process.argv[2]),process.argv[3],process.argv[4]));"#,
            ])
            .arg(&hook_path)
            .arg(record.to_string())
            .arg(&private_pem)
            .arg(&public_pem)
            .output()?;
        ensure!(
            auth_out.status.success(),
            "sign-zcode-launcher authorize failed: {}",
            String::from_utf8_lossy(&auth_out.stderr)
        );
        fs::write(app.join(MANIFEST_REL), &auth_out.stdout)?;

        let plist_reader = |p: &Path| -> Result<String> {
            let xml = fs::read_to_string(p)?;
            Ok(xml
                .split("<key>CFBundleIdentifier</key>")
                .nth(1)
                .and_then(|s| s.split("<string>").nth(1))
                .and_then(|s| s.split("</string>").next())
                .context("missing CFBundleIdentifier")?
                .to_owned())
        };

        let verified = validate_published_bundle(
            &broker,
            Some(&"a".repeat(40)),
            Some(&Product::Test.identifier()),
            &public_pem,
            plist_reader,
        )?;
        assert_eq!(verified["product"], Product::Test.identifier());

        // Reject mismatched live CDHash
        assert!(
            validate_published_bundle(
                &broker,
                Some(&"c".repeat(40)),
                Some(&Product::Test.identifier()),
                &public_pem,
                plist_reader,
            )
            .is_err()
        );

        // Reject wrong expected product
        assert!(
            validate_published_bundle(
                &broker,
                Some(&"a".repeat(40)),
                Some(PRODUCT_BASE),
                &public_pem,
                plist_reader,
            )
            .is_err()
        );

        // Reject untrusted publisher key
        let (_, other_pub) = generate_ed25519_keypair()?;
        assert!(
            validate_published_bundle(
                &broker,
                Some(&"a".repeat(40)),
                None,
                &other_pub,
                plist_reader
            )
            .is_err()
        );

        // Reject tampered component bytes on disk
        fs::write(&starter, b"tampered-starter-macho")?;
        assert!(
            validate_published_bundle(
                &broker,
                Some(&"a".repeat(40)),
                None,
                &public_pem,
                plist_reader
            )
            .is_err()
        );
        Ok(())
    }
}
