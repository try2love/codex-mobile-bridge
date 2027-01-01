//! The two frozen Windows products are the subjects of this upgrade test.
//! This stream is never opened by bridge-desktop or bridge-cli.
use super::{wait_child, *};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver},
};

const MAX_LINE: u64 = 4 * 1024 * 1024;

pub(super) struct Gateway {
    child: Child,
    replies: Receiver<Value>,
}

impl Gateway {
    pub fn start(exe: &Path, data: &Path, log: &Path) -> Result<Self> {
        require_hosted_windows()?;
        let mut cmd = Command::new(exe);
        cmd.arg("management-stream")
            .arg("--data-dir")
            .arg(data)
            .env_remove("GH_TOKEN")
            .env_remove("PSModulePath")
            .stderr(fs::File::create_new(log)?);
        Self::connect(&mut cmd)
    }

    fn connect(cmd: &mut Command) -> Result<Self> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut reader = BufReader::new(child.stdout.take().context("Missing gateway stdout")?);
        let (tx, replies) = mpsc::sync_channel(1);
        thread::spawn(move || {
            loop {
                let mut line = Vec::new();
                if reader
                    .by_ref()
                    .take(MAX_LINE)
                    .read_until(b'\n', &mut line)
                    .is_err()
                    || !line.ends_with(b"\n")
                {
                    return;
                }
                let Ok(reply) = serde_json::from_slice(&line) else {
                    return;
                };
                if tx.send(reply).is_err() {
                    return;
                }
            }
        });
        Ok(Self { child, replies })
    }

    fn accounts(&mut self, payload: Value, deadline: Instant) -> Result<Value> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .context("Management stream closed")?;
        writeln!(stdin, "{}", json!({"action":"accounts", "payload":payload}))?;
        stdin.flush()?;
        let mut reply = self
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .context("Packaged operation outcome unavailable")?;
        ensure!(
            reply["ok"] == true && reply["result"].is_object(),
            "Packaged management request failed"
        );
        Ok(reply["result"].take())
    }

    pub fn configure(&mut self, app: &Path) -> Result<()> {
        self.accounts(
            json!({"action":"configure", "desktopExecutable":app}),
            Instant::now() + Duration::from_secs(100),
        )?;
        Ok(())
    }

    pub fn initialize(&mut self, acknowledge: bool) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let mut request = json!({"action":"initializeDesktopRuntime", "confirmed":true,
            "tasksConfirmed":true, "requestId":id});
        if acknowledge {
            request["acknowledgeUnavailable"] = json!(true);
        }
        let deadline = Instant::now() + Duration::from_secs(100);
        let mut value = self.accounts(request, deadline)?;
        loop {
            let state = &value["switch"];
            ensure!(
                state["requestId"] == id && state["operation"] == "desktopRuntime",
                "Initialization response belongs to another operation"
            );
            let phase = state["phase"]
                .as_str()
                .context("Initialization phase missing")?;
            if matches!(phase, "complete" | "failed") {
                return Ok(
                    json!({"phase":phase, "taskStateUnavailable":state["taskStateUnavailable"] == true}),
                );
            }
            thread::sleep(Duration::from_secs(1));
            ensure!(Instant::now() < deadline, "Initialization timed out");
            value = self.accounts(json!({"action":"list"}), deadline)?;
        }
    }

    pub fn close(&mut self) -> Result<()> {
        drop(self.child.stdin.take());
        wait_child(&mut self.child, 40)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        if self.child.stdin.is_some() {
            let _ = self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_polls_read_only_and_only_acknowledges_a_known_unavailable_result() -> Result<()> {
        let mut cmd = Command::new("node");
        cmd.args(["-e", r#"
const lines = require('node:readline').createInterface({input:process.stdin});
let n=0, first;
lines.on('line', line=>{
    const {action,payload:p}=JSON.parse(line);
    if(action!=='accounts')process.exit(1);
    const expected=['configure','initializeDesktopRuntime','list','initializeDesktopRuntime'][n++];
    if(p.action!==expected)process.exit(2);
    if(n===2){
        if(!p.confirmed||!p.tasksConfirmed||p.acknowledgeUnavailable)process.exit(3);
        first=p.requestId;
    }
    if(n===4&&(!p.acknowledgeUnavailable||first===p.requestId))process.exit(4);
    console.log(JSON.stringify({ok:true,result:{switch:{operation:'desktopRuntime',requestId:p.requestId||first,
        phase:n===3?'failed':n===4?'complete':'preparing',taskStateUnavailable:n===3}}}));
});
lines.on('close',()=>{if(n!==4)process.exitCode=5;});"#]);
        let mut gateway = Gateway::connect(&mut cmd)?;
        gateway.configure(Path::new("fixture.exe"))?;
        assert_eq!(
            gateway.initialize(false)?,
            json!({"phase":"failed","taskStateUnavailable":true})
        );
        assert_eq!(gateway.initialize(true)?["phase"], "complete");
        gateway.close()
    }

    #[test]
    fn foreign_receipts_partial_lines_and_malformed_replies_never_replay() -> Result<()> {
        for response in [
            "invalid\n",
            "{",
            r#"{"ok":true,"result":{"switch":{"operation":"desktopRuntime","phase":"complete","requestId":"other"}}}
"#,
        ] {
            let mut cmd = Command::new("node");
            cmd.args([
                "-e",
                r#"
let requests=0;
require('node:readline').createInterface({input:process.stdin}).on('line',()=>{
    if(++requests>1)process.exit(1);
    process.stdout.write(process.env.TEST_RESPONSE,()=>process.exit(0));
});"#,
            ])
            .env("TEST_RESPONSE", response);
            let mut gateway = Gateway::connect(&mut cmd)?;
            assert!(gateway.initialize(false).is_err());
            gateway.close()?;
        }
        Ok(())
    }
}
