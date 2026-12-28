use anyhow::{Context, Result};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

// The dialog plugin maps window close and Esc to the second custom label.
// Only the explicit affirmative label may authorize a change.
fn accepted(answer: MessageDialogResult, affirmative: &str) -> bool {
    matches!(answer, MessageDialogResult::Custom(label) if label == affirmative)
}

pub(crate) async fn ask(
    app: &AppHandle,
    title: &str,
    prompt: String,
    affirmative: &'static str,
    cancel: &'static str,
) -> Result<bool> {
    let main = app.get_webview_window("main").context("本机主窗口已关闭")?;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(prompt)
        .title(title)
        .parent(&main)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            affirmative.into(),
            cancel.into(),
        ))
        .show_with_result(move |answer| {
            let _ = sender.send(accepted(answer, affirmative));
        });
    receiver.await.context("确认对话框已关闭")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissing_or_returning_the_cancel_label_never_confirms() {
        use MessageDialogResult::*;
        for label in [
            "删除所选缓存",
            "Delete downloads",
            "部署助手",
            "导入目标",
            "下载并打开",
            "Download and open",
        ] {
            for answer in [
                Cancel,
                No,
                Ok,
                Yes,
                Custom("取消".into()),
                Custom("Cancel".into()),
            ] {
                assert!(!accepted(answer, label));
            }
            assert!(accepted(Custom(label.into()), label));
        }
    }
}
