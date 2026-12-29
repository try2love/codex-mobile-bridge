//! Windows Claude Desktop has a quiet quit contract. Only invoke an existing,
//! visible native Exit item. Opening menus or restoring the window is forbidden.
use crate::codex_quit::windows::{
    ComApartment, claude_main_window, ensure_element_owner, ensure_visible_enabled, menu_items,
};
use crate::process_snapshot::{processes_with_parents, verified_launch};
use crate::{ProcessSnapshot, snapshot_processes_for_executable};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
        IUIAutomationWindowPattern, UIA_InvokePatternId, UIA_MenuItemControlTypeId,
        UIA_WindowPatternId,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongPtrW, WS_DISABLED};

type Check<T> = Result<T, &'static str>;
const CHANGED: &str = "Claude 进程或窗口已变化，请重新检查后再确认退出";
const UNAVAILABLE: &str = "Claude 当前没有可核验的后台退出入口，请在电脑端正常退出";

#[derive(PartialEq, Eq)]
struct Member {
    process: ProcessSnapshot,
    parent: u32,
    command: [u8; 32],
    child: bool,
}

#[derive(PartialEq, Eq)]
pub struct ClaudeDesktopTarget {
    image: PathBuf,
    members: Vec<Member>,
    pid: u32,
    window: isize,
}

fn main_pid(members: &[Member]) -> Check<u32> {
    let mut roots = members.iter().filter(|member| !member.child);
    let main = roots.next().ok_or(CHANGED)?;
    if roots.next().is_some() {
        return Err(CHANGED);
    }
    for member in members.iter().filter(|member| member.child) {
        let mut cursor = member;
        // Chromium may create nested utilities. An orphan, cycle or reused
        // parent PID cannot establish ownership by this desktop generation.
        for _ in 0..members.len() {
            let parent = members
                .iter()
                .find(|item| item.process.pid == cursor.parent)
                .ok_or(CHANGED)?;
            if parent.process.creation_time_100ns > cursor.process.creation_time_100ns {
                return Err(CHANGED);
            }
            cursor = parent;
            if !cursor.child {
                break;
            }
        }
        if cursor.process.pid != main.process.pid {
            return Err(CHANGED);
        }
    }
    Ok(main.process.pid)
}

impl ClaudeDesktopTarget {
    pub fn main_process(&self) -> &ProcessSnapshot {
        &self
            .members
            .iter()
            .find(|member| member.process.pid == self.pid)
            .expect("validated Claude main process")
            .process
    }

    pub fn inspect(image: &Path) -> Check<Option<Self>> {
        let processes = processes_with_parents(image).map_err(|_| CHANGED)?;
        if processes.is_empty() {
            return Ok(None);
        }
        let mut members = Vec::with_capacity(processes.len());
        for (process, parent) in processes {
            let (command, child) = verified_launch(&process).map_err(|_| CHANGED)?;
            members.push(Member {
                process,
                parent,
                command,
                child,
            });
        }
        let pid = main_pid(&members)?;
        let window = claude_main_window(pid).map_err(|_| UNAVAILABLE)?;
        Ok(Some(Self {
            image: image.into(),
            members,
            pid,
            window,
        }))
    }

    pub fn exited(&self) -> Check<bool> {
        // Shutdown can disable the main window or invalidate an in-progress
        // query before the process is signalled. Repeat only the observation.
        let settle = Instant::now() + Duration::from_secs(1);
        loop {
            let observed = snapshot_processes_for_executable(&self.image);
            if let Ok(remaining) = &observed {
                if remaining
                    .iter()
                    .any(|item| !self.members.iter().any(|old| old.process == *item))
                {
                    return Err(CHANGED);
                }
                let main_alive = remaining.iter().any(|item| item.pid == self.pid);
                if !main_alive
                    || unsafe { GetWindowLongPtrW(self.window as *mut _, GWL_STYLE) }
                        & WS_DISABLED as isize
                        == 0
                {
                    return Ok(remaining.is_empty());
                }
            }
            if Instant::now() >= settle {
                return Err(if observed.is_ok() {
                    "Claude 有待处理的原生对话框，请在电脑端确认或取消"
                } else {
                    "无法核实 Claude 退出结果，请在电脑端检查"
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    // The caller owns the cancellation boundary and the task inventory. A
    // successful commit means dispatch is possible even if Invoke never returns.
    pub fn request_quit(&self, commit: impl FnOnce() -> bool) -> Check<()> {
        let _apartment = ComApartment::initialize().map_err(|_| UNAVAILABLE)?;
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(|_| UNAVAILABLE)?;
        let root = unsafe { automation.ElementFromHandle(HWND(self.window as *mut _)) }
            .map_err(|_| UNAVAILABLE)?;
        let before = self.exit_item(&automation, &root)?;
        let current = self.exit_item(&automation, &root)?;
        if !unsafe { automation.CompareElements(&before, &current) }
            .map_err(|_| CHANGED)?
            .as_bool()
        {
            return Err(CHANGED);
        }
        let invoke = unsafe {
            current.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
        }
        .map_err(|_| UNAVAILABLE)?;
        if !self.enabled_exit(&current)?
            || Self::inspect(&self.image)?.as_ref() != Some(self)
            || !commit()
        {
            return Err(CHANGED);
        }
        // Invoke errors can follow delivery. Only observing exit proves success.
        let _ = unsafe { invoke.Invoke() };
        Ok(())
    }

    fn enabled_exit(&self, item: &IUIAutomationElement) -> Check<bool> {
        ensure_element_owner(item, self.pid).map_err(|_| CHANGED)?;
        let kind = unsafe { item.CurrentControlType() }.map_err(|_| CHANGED)?;
        let name = unsafe { item.CurrentName() }
            .map_err(|_| CHANGED)?
            .to_string();
        Ok(kind == UIA_MenuItemControlTypeId
            && matches!(name.as_str(), "Exit" | "退出" | "結束")
            && ensure_visible_enabled(item).is_ok())
    }

    fn exit_item(
        &self,
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
    ) -> Check<IUIAutomationElement> {
        ensure_element_owner(root, self.pid).map_err(|_| CHANGED)?;
        ensure_visible_enabled(root).map_err(|_| UNAVAILABLE)?;
        let window =
            unsafe { root.GetCurrentPatternAs::<IUIAutomationWindowPattern>(UIA_WindowPatternId) }
                .map_err(|_| UNAVAILABLE)?;
        if unsafe { window.CurrentIsModal() }
            .map_err(|_| UNAVAILABLE)?
            .as_bool()
        {
            return Err(UNAVAILABLE);
        }
        let items = menu_items(automation, root, self.pid).map_err(|_| UNAVAILABLE)?;
        let mut found = None;
        for index in 0..unsafe { items.Length() }.map_err(|_| UNAVAILABLE)? {
            let item = unsafe { items.GetElement(index) }.map_err(|_| UNAVAILABLE)?;
            if self.enabled_exit(&item)? && found.replace(item).is_some() {
                return Err(UNAVAILABLE);
            }
        }
        found.ok_or(UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(pid: u32, parent: u32, child: bool) -> Member {
        Member {
            process: ProcessSnapshot {
                pid,
                creation_time_100ns: 10,
                image_path: "Claude.exe".into(),
                user_sid: "fixture".into(),
            },
            parent,
            command: [0; 32],
            child,
        }
    }

    #[test]
    fn only_one_main_with_a_complete_utility_tree() {
        let mut tree = [
            member(11, 0, false),
            member(12, 11, true),
            member(13, 12, true),
        ];
        assert_eq!(main_pid(&tree), Ok(11));
        assert!(main_pid(&tree[1..]).is_err());
        tree[1].parent = 13;
        assert!(main_pid(&tree).is_err());
        tree[1].parent = 11;
        tree[0].process.creation_time_100ns += 1;
        assert!(main_pid(&tree).is_err());
        tree[1].child = false;
        assert!(main_pid(&tree).is_err());
    }
}
