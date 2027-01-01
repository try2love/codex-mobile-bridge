use crate::ProcessSnapshot;
#[cfg(windows)]
use crate::process_snapshot::process_snapshot_for_pid;
use std::io;
use std::time::Duration;

#[cfg(any(windows, test))]
const QUIT_LABELS: [&str; 4] = ["退出 Codex", "Quit Codex", "退出 ChatGPT", "Quit ChatGPT"];
#[cfg(any(windows, test))]
const CTRL_Q: &str = "Ctrl+Q";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CodexQuitOutcome {
    NotSubmitted { reason: String },
    OutcomeUnknown { reason: String },
}

pub fn request_codex_normal_quit(snapshot: &ProcessSnapshot) -> CodexQuitOutcome {
    request_codex_normal_quit_checked(snapshot, || Ok(()))
}

/// The caller rechecks task ownership and persists its single-dispatch receipt
/// immediately before Invoke. Returning an error guarantees no Quit dispatch.
pub fn request_codex_normal_quit_checked(
    snapshot: &ProcessSnapshot,
    before_submit: impl FnOnce() -> Result<(), String>,
) -> CodexQuitOutcome {
    #[cfg(windows)]
    {
        windows::request_codex_normal_quit(snapshot, before_submit)
    }
    #[cfg(not(windows))]
    {
        let _ = (snapshot, before_submit);
        CodexQuitOutcome::NotSubmitted {
            reason: "Codex UI Automation quit is only available on Windows".into(),
        }
    }
}

pub fn wait_for_exact_process_exit(
    snapshot: &ProcessSnapshot,
    timeout: Duration,
) -> io::Result<bool> {
    #[cfg(windows)]
    {
        windows::wait_for_exact_process_exit(snapshot, timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = (snapshot, timeout);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "exact process exit waiting is only available on Windows",
        ))
    }
}

#[cfg(any(windows, test))]
fn process_identity_matches(expected: &ProcessSnapshot, observed: &ProcessSnapshot) -> bool {
    expected.pid == observed.pid
        && expected.creation_time_100ns == observed.creation_time_100ns
        && expected.image_path == observed.image_path
        && expected.user_sid == observed.user_sid
}

#[cfg(any(windows, test))]
fn is_quit_label(label: &str) -> bool {
    // The current Chromium accessibility tree may put the shortcut in Name.
    QUIT_LABELS.contains(&label.strip_suffix(" Ctrl+Q").unwrap_or(label))
}

#[cfg(any(windows, test))]
fn is_ctrl_q_quit(label: &str, accelerator: &str, child_texts: &[String]) -> bool {
    let shortcuts = child_texts.iter().filter(|text| *text == CTRL_Q).count();
    is_quit_label(label)
        && (accelerator.is_empty() || accelerator == CTRL_Q)
        && shortcuts <= 1
        && (label.ends_with(" Ctrl+Q") || accelerator == CTRL_Q || shortcuts == 1)
}

#[cfg(any(windows, test))]
fn is_eligible_main_window(
    expected_pid: u32,
    owner_pid: u32,
    class_name: &str,
    visible: bool,
    tool_window: bool,
    cloaked: bool,
) -> bool {
    expected_pid == owner_pid
        && class_name == "Chrome_WidgetWin_1"
        && visible
        && !tool_window
        && !cloaked
}

#[cfg(windows)]
pub(crate) mod windows {
    use super::*;
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use ::windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use ::windows::Win32::System::Variant::VARIANT as AutomationVariant;
    use ::windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationElementArray,
        IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, TreeScope_Descendants,
        UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_E_NOTSUPPORTED,
        UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_MenuItemControlTypeId,
        UIA_TextControlTypeId,
    };
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::thread;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{
        CloseHandle as SysCloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_FAILED,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowThreadProcessId,
        IsWindowVisible, WS_EX_TOOLWINDOW,
    };

    const WINDOW_CLASS_CAPACITY: i32 = 256;
    const MENU_WAIT: Duration = Duration::from_millis(1800);
    const MENU_POLL: Duration = Duration::from_millis(30);

    pub(crate) struct ComApartment;

    impl ComApartment {
        pub(crate) fn initialize() -> Result<Self, String> {
            let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if result.0 < 0 {
                return Err(format!("COM initialization failed: {result:?}"));
            }
            Ok(Self)
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    struct ProcessHandle(windows_sys::Win32::Foundation::HANDLE);

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            unsafe { SysCloseHandle(self.0) };
        }
    }

    struct WindowSearch {
        pid: u32,
        claude: bool,
        windows: Vec<isize>,
        error: Option<String>,
    }

    pub(super) fn request_codex_normal_quit(
        snapshot: &ProcessSnapshot,
        before_submit: impl FnOnce() -> Result<(), String>,
    ) -> CodexQuitOutcome {
        match request(snapshot, before_submit) {
            Ok(()) => CodexQuitOutcome::OutcomeUnknown {
                reason: "Quit Invoke was submitted; process exit has not been verified".into(),
            },
            Err(RequestFailure::NotSubmitted(reason)) => CodexQuitOutcome::NotSubmitted { reason },
            Err(RequestFailure::OutcomeUnknown(reason)) => {
                CodexQuitOutcome::OutcomeUnknown { reason }
            }
        }
    }

    enum RequestFailure {
        NotSubmitted(String),
        OutcomeUnknown(String),
    }

    impl From<String> for RequestFailure {
        fn from(reason: String) -> Self {
            Self::NotSubmitted(reason)
        }
    }

    fn request(
        snapshot: &ProcessSnapshot,
        before_submit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), RequestFailure> {
        revalidate_process(snapshot).map_err(RequestFailure::NotSubmitted)?;
        let main_window = unique_main_window(snapshot.pid).map_err(RequestFailure::NotSubmitted)?;
        let _apartment = ComApartment::initialize().map_err(RequestFailure::NotSubmitted)?;
        let automation: IUIAutomation = unsafe {
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|error| RequestFailure::NotSubmitted(error.to_string()))?
        };
        let root = unsafe { automation.ElementFromHandle(HWND(main_window as *mut c_void)) }
            .map_err(|error| RequestFailure::NotSubmitted(error.to_string()))?;
        ensure_element_owner(&root, snapshot.pid).map_err(RequestFailure::NotSubmitted)?;

        if find_unique_by_automation_id(
            &automation,
            &root,
            snapshot.pid,
            "application-menu-content",
        )
        .map_err(RequestFailure::NotSubmitted)?
        .is_none()
        {
            let trigger = find_unique_menu_trigger(&automation, &root, snapshot.pid)
                .map_err(RequestFailure::NotSubmitted)?;
            ensure_same_main_window(snapshot.pid, main_window)
                .map_err(RequestFailure::NotSubmitted)?;
            let expansion = unsafe {
                trigger.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
            };
            match expansion {
                Ok(pattern) => {
                    revalidate_process(snapshot).map_err(RequestFailure::NotSubmitted)?;
                    unsafe { pattern.Expand() }.map_err(|error| {
                        RequestFailure::NotSubmitted(format!(
                            "File menu expansion failed without retry: {error}"
                        ))
                    })?;
                }
                Err(error) if error.code().0 as u32 == UIA_E_NOTSUPPORTED => {
                    let pattern = unsafe {
                        trigger
                            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    }
                    .map_err(|invoke_error| {
                        RequestFailure::NotSubmitted(format!(
                            "File menu trigger has no expansion or Invoke pattern: {invoke_error}"
                        ))
                    })?;
                    revalidate_process(snapshot).map_err(RequestFailure::NotSubmitted)?;
                    unsafe { pattern.Invoke() }.map_err(|invoke_error| {
                        RequestFailure::NotSubmitted(format!(
                            "File menu trigger Invoke failed without retry: {invoke_error}"
                        ))
                    })?;
                }
                Err(error) => {
                    return Err(RequestFailure::NotSubmitted(format!(
                        "File menu ExpandCollapse pattern lookup failed: {error}"
                    )));
                }
            }
        }

        let quit_item = wait_for_quit_item(&automation, &root, snapshot.pid)?;
        let invoke = unsafe {
            quit_item.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
        }
        .map_err(|error| {
            RequestFailure::NotSubmitted(format!("Quit Invoke pattern is unavailable: {error}"))
        })?;

        ensure_same_main_window(snapshot.pid, main_window).map_err(RequestFailure::NotSubmitted)?;
        ensure_element_owner(&quit_item, snapshot.pid).map_err(RequestFailure::NotSubmitted)?;
        ensure_visible_enabled(&quit_item).map_err(RequestFailure::NotSubmitted)?;
        revalidate_process(snapshot).map_err(RequestFailure::NotSubmitted)?;
        before_submit().map_err(RequestFailure::NotSubmitted)?;
        match unsafe { invoke.Invoke() } {
            Ok(()) => Ok(()),
            Err(error) => Err(RequestFailure::OutcomeUnknown(format!(
                "Quit Invoke returned an error after the single dispatch attempt: {error}"
            ))),
        }
    }

    fn revalidate_process(expected: &ProcessSnapshot) -> Result<(), String> {
        let observed = process_snapshot_for_pid(expected.pid)
            .map_err(|error| format!("Codex process identity could not be revalidated: {error}"))?
            .ok_or_else(|| "Codex process exited before Quit could be submitted".to_string())?;
        if process_identity_matches(expected, &observed) {
            Ok(())
        } else {
            Err("Codex process identity changed before Quit could be submitted".into())
        }
    }

    fn unique_main_window(pid: u32) -> Result<isize, String> {
        single_window(pid, false)
    }

    pub(crate) fn claude_main_window(pid: u32) -> Result<isize, String> {
        single_window(pid, true)
    }

    fn single_window(pid: u32, claude: bool) -> Result<isize, String> {
        let mut search = WindowSearch {
            pid,
            claude,
            windows: Vec::new(),
            error: None,
        };
        let completed = unsafe {
            EnumWindows(
                Some(enumerate_main_window),
                (&mut search as *mut WindowSearch) as isize,
            )
        };
        if let Some(error) = search.error {
            return Err(error);
        }
        if completed == 0 {
            return Err("top-level window enumeration failed".into());
        }
        if search.windows.len() != 1 {
            return Err(format!(
                "expected one eligible visible main window, found {}",
                search.windows.len()
            ));
        }
        Ok(search.windows[0])
    }

    unsafe extern "system" fn enumerate_main_window(
        hwnd: windows_sys::Win32::Foundation::HWND,
        parameter: isize,
    ) -> i32 {
        let search = unsafe { &mut *(parameter as *mut WindowSearch) };
        let mut owner_pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner_pid) };
        if owner_pid != search.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }

        let mut class_name = [0u16; WINDOW_CLASS_CAPACITY as usize];
        let length = unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), WINDOW_CLASS_CAPACITY) };
        if length <= 0 {
            search.error = Some("window class could not be verified".into());
            return 0;
        }
        let class_name = String::from_utf16_lossy(&class_name[..length as usize]);
        let tool_window =
            unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & (WS_EX_TOOLWINDOW as isize) != 0;
        if !search.claude && (class_name != "Chrome_WidgetWin_1" || tool_window) {
            return 1;
        }

        let mut cloaked = 0u32;
        let result = unsafe {
            DwmGetWindowAttribute(
                HWND(hwnd),
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                size_of::<u32>() as u32,
            )
        };
        if let Err(error) = result {
            search.error = Some(format!("window cloak state could not be verified: {error}"));
            return 0;
        }
        if search.claude {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GWL_STYLE, GetWindowTextW, WS_DISABLED,
            };
            if cloaked != 0 {
                return 1;
            }
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
            if class_name == "#32770" || style == 0 || style & WS_DISABLED as isize != 0 {
                search.error = Some("Claude has a pending dialog or unavailable window".into());
                return 0;
            }
            let mut title = [0u16; WINDOW_CLASS_CAPACITY as usize];
            let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), WINDOW_CLASS_CAPACITY) };
            let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
            if !tool_window
                && !title.is_empty()
                && !title.starts_with("Developer Tools")
                && !title.starts_with("DevTools")
            {
                search.windows.push(hwnd as isize);
            }
            return 1;
        }
        if is_eligible_main_window(
            search.pid,
            owner_pid,
            &class_name,
            true,
            tool_window,
            cloaked != 0,
        ) {
            search.windows.push(hwnd as isize);
        }
        1
    }

    fn ensure_same_main_window(pid: u32, expected: isize) -> Result<(), String> {
        let observed = unique_main_window(pid)?;
        if observed == expected {
            Ok(())
        } else {
            Err("Codex main window changed before menu interaction".into())
        }
    }

    fn find_unique_by_automation_id(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        pid: u32,
        automation_id: &str,
    ) -> Result<Option<IUIAutomationElement>, String> {
        let condition = unsafe {
            automation.CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &AutomationVariant::from(automation_id),
            )
        }
        .map_err(|error| error.to_string())?;
        let elements = unsafe { root.FindAll(TreeScope_Descendants, &condition) }
            .map_err(|error| error.to_string())?;
        unique_owned_element(&elements, pid)
    }

    fn unique_owned_element(
        elements: &IUIAutomationElementArray,
        pid: u32,
    ) -> Result<Option<IUIAutomationElement>, String> {
        let mut matches = Vec::new();
        let length = unsafe { elements.Length() }.map_err(|error| error.to_string())?;
        for index in 0..length {
            let element =
                unsafe { elements.GetElement(index) }.map_err(|error| error.to_string())?;
            ensure_element_owner(&element, pid)?;
            matches.push(element);
        }
        match matches.len() {
            0 => Ok(None),
            1 => Ok(matches.pop()),
            count => Err(format!("expected one UI Automation element, found {count}")),
        }
    }

    fn find_unique_menu_trigger(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        pid: u32,
    ) -> Result<IUIAutomationElement, String> {
        let trigger = find_unique_by_automation_id(
            automation,
            root,
            pid,
            "application-menu-trigger-file-menu",
        )?
        .ok_or_else(|| "Codex File menu trigger is unavailable".to_string())?;
        ensure_menu_item(&trigger, pid)?;
        ensure_visible_enabled(&trigger)?;
        Ok(trigger)
    }

    fn wait_for_quit_item(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        pid: u32,
    ) -> Result<IUIAutomationElement, String> {
        let deadline = Instant::now() + MENU_WAIT;
        loop {
            if let Some(menu) =
                find_unique_by_automation_id(automation, root, pid, "application-menu-content")?
            {
                // Chromium can publish the menu container before its children.
                // Only repeat discovery. Never reopen File or retry a dispatch.
                if let Some(item) = find_unique_quit_item(automation, &menu, pid)? {
                    return Ok(item);
                }
            }
            if Instant::now() >= deadline {
                return Err("Codex Quit item did not appear within the bounded wait".into());
            }
            thread::sleep(MENU_POLL);
        }
    }

    pub(crate) fn menu_items(
        automation: &IUIAutomation,
        menu: &IUIAutomationElement,
        pid: u32,
    ) -> Result<IUIAutomationElementArray, String> {
        ensure_element_owner(menu, pid)?;
        let condition = unsafe {
            automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &AutomationVariant::from(UIA_MenuItemControlTypeId.0),
            )
        }
        .map_err(|error| error.to_string())?;
        unsafe { menu.FindAll(TreeScope_Descendants, &condition) }
            .map_err(|error| error.to_string())
    }

    fn find_unique_quit_item(
        automation: &IUIAutomation,
        menu: &IUIAutomationElement,
        pid: u32,
    ) -> Result<Option<IUIAutomationElement>, String> {
        let elements = menu_items(automation, menu, pid)?;
        let length = unsafe { elements.Length() }.map_err(|error| error.to_string())?;
        let mut quit = None;
        for index in 0..length {
            let item = unsafe { elements.GetElement(index) }.map_err(|error| error.to_string())?;
            ensure_element_owner(&item, pid)?;
            let name = unsafe { item.CurrentName() }.map_err(|error| error.to_string())?;
            let name = name.to_string();
            if !is_quit_label(&name) {
                continue;
            }
            ensure_visible_enabled(&item)?;
            if quit.is_some() {
                return Err("multiple Codex Quit menu items were found".into());
            }
            let accelerator = unsafe { item.CurrentAcceleratorKey() }
                .map_err(|error| error.to_string())?
                .to_string();
            let child_texts = child_texts_named_ctrl_q(automation, &item, pid)?;
            if !is_ctrl_q_quit(&name, &accelerator, &child_texts) {
                return Err("Codex Quit item lacks an exact Ctrl+Q shortcut".into());
            }
            quit = Some(item);
        }
        Ok(quit)
    }

    fn child_texts_named_ctrl_q(
        automation: &IUIAutomation,
        item: &IUIAutomationElement,
        pid: u32,
    ) -> Result<Vec<String>, String> {
        let condition = unsafe {
            automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &AutomationVariant::from(UIA_TextControlTypeId.0),
            )
        }
        .map_err(|error| error.to_string())?;
        let elements = unsafe { item.FindAll(TreeScope_Descendants, &condition) }
            .map_err(|error| error.to_string())?;
        let length = unsafe { elements.Length() }.map_err(|error| error.to_string())?;
        let mut texts = Vec::new();
        for index in 0..length {
            let element =
                unsafe { elements.GetElement(index) }.map_err(|error| error.to_string())?;
            ensure_element_owner(&element, pid)?;
            let name = unsafe { element.CurrentName() }.map_err(|error| error.to_string())?;
            let name = name.to_string();
            if name == CTRL_Q {
                texts.push(CTRL_Q.to_string());
            }
        }
        Ok(texts)
    }

    pub(crate) fn ensure_element_owner(
        element: &IUIAutomationElement,
        pid: u32,
    ) -> Result<(), String> {
        if unsafe { element.CurrentProcessId() }.map_err(|error| error.to_string())? == pid as i32 {
            Ok(())
        } else {
            Err("UI Automation element belongs to a different process".into())
        }
    }

    fn ensure_menu_item(element: &IUIAutomationElement, pid: u32) -> Result<(), String> {
        ensure_element_owner(element, pid)?;
        if unsafe { element.CurrentControlType() }.map_err(|error| error.to_string())?
            != UIA_MenuItemControlTypeId
        {
            return Err("Codex File menu trigger is not a MenuItem".into());
        }
        Ok(())
    }

    pub(crate) fn ensure_visible_enabled(element: &IUIAutomationElement) -> Result<(), String> {
        if unsafe { element.CurrentIsOffscreen() }.map_err(|error| error.to_string())? != false {
            return Err("UI Automation control is offscreen".into());
        }
        if unsafe { element.CurrentIsEnabled() }.map_err(|error| error.to_string())? == false {
            return Err("UI Automation control is disabled".into());
        }
        Ok(())
    }

    pub(super) fn wait_for_exact_process_exit(
        snapshot: &ProcessSnapshot,
        timeout: Duration,
    ) -> io::Result<bool> {
        let Some(before) = process_snapshot_for_pid(snapshot.pid)? else {
            return Ok(true);
        };
        if !process_identity_matches(snapshot, &before) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target process identity changed before waiting",
            ));
        }

        let process = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                snapshot.pid,
            )
        };
        if process.is_null() {
            let error = unsafe { GetLastError() };
            if error == ERROR_INVALID_PARAMETER {
                return Ok(true);
            }
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let process = ProcessHandle(process);

        let after = process_snapshot_for_pid(snapshot.pid)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "target process exited or changed before its wait handle was verified",
            )
        })?;
        if !process_identity_matches(snapshot, &after) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target process identity changed before waiting",
            ));
        }

        let milliseconds = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        match unsafe { WaitForSingleObject(process.0, milliseconds) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(
                "target process wait returned an unknown status",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn snapshot() -> ProcessSnapshot {
        ProcessSnapshot {
            pid: 48,
            creation_time_100ns: 100,
            image_path: PathBuf::from(r"C:\Apps\Codex.exe"),
            user_sid: "S-1-5-21-42".into(),
        }
    }

    #[test]
    fn process_identity_requires_every_snapshot_field_to_match() {
        let expected = snapshot();
        assert!(process_identity_matches(&expected, &expected));

        let mut observed = expected.clone();
        observed.pid += 1;
        assert!(!process_identity_matches(&expected, &observed));
        observed = expected.clone();
        observed.creation_time_100ns += 1;
        assert!(!process_identity_matches(&expected, &observed));
        observed = expected.clone();
        observed.image_path = PathBuf::from(r"C:\Other\Codex.exe");
        assert!(!process_identity_matches(&expected, &observed));
        observed = expected.clone();
        observed.user_sid = "S-1-5-21-43".into();
        assert!(!process_identity_matches(&expected, &observed));
    }

    #[test]
    fn quit_labels_and_ctrl_q_require_exact_match_and_unique_text() {
        for label in QUIT_LABELS {
            assert!(is_ctrl_q_quit(label, "Ctrl+Q", &[]));
            assert!(is_ctrl_q_quit(label, "", &["Ctrl+Q".into()]));
            let combined = format!("{label} Ctrl+Q");
            assert!(is_ctrl_q_quit(&combined, "", &[]));
            assert!(!is_ctrl_q_quit(&combined, "Ctrl+W", &[]));
        }
        for other in [
            "Quit ChatGPT Ctrl+Q extra",
            "Quit ChatGPT Ctrl+Q Ctrl+Q",
            "Quit ChatGPT Ctrl+Shift+Q",
            "Quit Claude Ctrl+Q",
            "退出登录 Ctrl+Q",
            "Close Ctrl+W",
        ] {
            assert!(!is_ctrl_q_quit(other, "Ctrl+Q", &[]));
        }
        assert!(!is_ctrl_q_quit("Quit Codex (new window)", "Ctrl+Q", &[]));
        assert!(!is_ctrl_q_quit("Quit Codex", "Ctrl+Shift+Q", &[]));
        assert!(!is_ctrl_q_quit(
            "Quit Codex",
            "",
            &["Ctrl+Q".into(), "Ctrl+Q".into()]
        ));
    }

    #[test]
    fn main_window_decision_rejects_ambiguous_or_unsafe_candidate_properties() {
        assert!(is_eligible_main_window(
            48,
            48,
            "Chrome_WidgetWin_1",
            true,
            false,
            false
        ));
        assert!(!is_eligible_main_window(
            48,
            49,
            "Chrome_WidgetWin_1",
            true,
            false,
            false
        ));
        assert!(!is_eligible_main_window(
            48,
            48,
            "Chrome_WidgetWin_1",
            false,
            false,
            false
        ));
        assert!(!is_eligible_main_window(
            48,
            48,
            "Chrome_WidgetWin_1",
            true,
            true,
            false
        ));
        assert!(!is_eligible_main_window(
            48,
            48,
            "Chrome_WidgetWin_1",
            true,
            false,
            true
        ));
        assert!(!is_eligible_main_window(
            48,
            48,
            "OtherWindow",
            true,
            false,
            false
        ));
    }
}
