//! Bounded, read-only accessibility diagnostics for the official WeChat desktop app.
//! Text-bearing controls are deliberately redacted: message bodies and input values
//! must never be included in diagnostic output.

#[cfg(target_os = "macos")]
pub fn wechat_process_ids() -> Result<Vec<u32>,String> {
    let mut process_ids=Vec::new();
    for process_name in ["WeChat","Weixin"] {
        let output=std::process::Command::new("pgrep").args(["-x",process_name]).output()
            .map_err(|e|format!("无法查询 WeChat 进程：{e}"))?;
        if output.status.success() {
            for pid in String::from_utf8_lossy(&output.stdout).lines()
                .filter_map(|line|line.trim().parse::<u32>().ok()) {
                if !process_ids.contains(&pid) { process_ids.push(pid); }
            }
        }
    }
    Ok(process_ids)
}

#[cfg(target_os = "macos")]
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    use axuielement::AXUIElement;
    if !axuielement::prelude::is_process_trusted() {
        return Err("macOS Accessibility permission is not granted to wxflow".to_owned());
    }
    let process_ids=wechat_process_ids()?;
    if process_ids.is_empty() {
        return Err("未检测到 WeChat / Weixin 桌面进程，请先打开官方微信".to_owned());
    }
    let mut remaining=900usize;
    let mut applications=Vec::new();
    let mut errors=Vec::new();
    for pid in &process_ids {
        let Ok(native_pid)=i32::try_from(*pid) else { errors.push(format!("process {pid}: invalid process id")); continue; };
        match AXUIElement::from_pid(native_pid) {
            Some(app)=>{
                if let Err(error)=app.set_timeout(1.0) {
                    errors.push(format!("process {pid}: {error}"));
                    continue;
                }
                applications.push(serde_json::json!({"processId":pid,"tree":macos_node(&app,0,&mut remaining)}));
            }
            None=>errors.push(format!("process {pid}: unable to create accessibility element")),
        }
    }
    Ok(serde_json::json!({"platform":"macos","processIds":process_ids,"remainingNodeBudget":remaining,
        "applications":applications,"errors":errors,
        "privacy":"Text-bearing AXValue, static text labels, and message content are redacted. Only control metadata is returned."}))
}

#[cfg(target_os = "macos")]
fn macos_node(
    element:&axuielement::AXUIElement,
    depth:usize,
    remaining:&mut usize,
)->serde_json::Value {
    if *remaining==0 { return serde_json::json!({"truncated":true}); }
    *remaining-=1;
    let read=|name:&str|element.string_attribute(name).ok().flatten()
        .map(|value|value.chars().take(120).collect::<String>());
    let role=read("AXRole");
    let mut node=serde_json::Map::new();
    if let Some(value)=&role { node.insert("role".to_owned(),serde_json::Value::String(value.clone())); }
    for (key,attribute) in [
        ("subrole","AXSubrole"),("identifier","AXIdentifier")
    ] {
        if let Some(value)=read(attribute) { node.insert(key.to_owned(),serde_json::Value::String(value)); }
    }
    // Titles/descriptions are omitted for static text and unknown roles because
    // some WeChat versions expose message contents as accessibility labels.
    let safe_label_role=macos_role_may_expose_label(role.as_deref());
    if safe_label_role {
        if let Some(value)=read("AXTitle") { node.insert("title".to_owned(),serde_json::Value::String(value)); }
        if let Some(value)=read("AXDescription") { node.insert("description".to_owned(),serde_json::Value::String(value)); }
    }
    if let Ok(Some(enabled))=element.bool_attribute("AXEnabled") {
        node.insert("enabled".to_owned(),serde_json::Value::Bool(enabled));
    }
    if let Ok(Some(focused))=element.bool_attribute("AXFocused") {
        node.insert("focused".to_owned(),serde_json::Value::Bool(focused));
    }
    if depth<8 && *remaining>0 {
        if let Ok(children)=element.children() {
            let mut items=Vec::new();
            for child in children.into_iter().take(50) {
                if *remaining==0 { break; }
                items.push(macos_node(&child,depth+1,remaining));
            }
            node.insert("children".to_owned(),serde_json::Value::Array(items));
        }
    }
    serde_json::Value::Object(node)
}

#[cfg(target_os = "windows")]
pub fn wechat_process_ids() -> Result<Vec<u32>,String> {
    let output=std::process::Command::new("tasklist").args(["/FO","CSV","/NH"]).output()
        .map_err(|e|format!("无法查询 Windows 进程列表：{e}"))?;
    if !output.status.success() { return Err("读取 Windows 进程列表失败".to_owned()); }
    let process_list=String::from_utf8_lossy(&output.stdout);
    Ok(process_list.lines().filter_map(|line|{
        let columns:Vec<&str>=line.split(',').collect();
        let image=columns.first()?.trim().trim_matches('"');
        if !image.eq_ignore_ascii_case("WeChat.exe") && !image.eq_ignore_ascii_case("Weixin.exe") { return None; }
        columns.get(1)?.trim().trim_matches('"').parse().ok()
    }).collect())
}

#[cfg(target_os = "windows")]
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    use uiautomation::{UIAutomation,UIElement,UITreeWalker};
    let process_ids=wechat_process_ids()?;
    if process_ids.is_empty() {
        return Err("未检测到 WeChat.exe / Weixin.exe，请先打开官方微信".to_owned());
    }
    let automation=UIAutomation::new().map_err(|e|format!("初始化 Windows UI Automation 失败：{e}"))?;
    let root=automation.get_root_element().map_err(|e|format!("读取桌面 UI 根节点失败：{e}"))?;
    let walker=automation.get_control_view_walker().map_err(|e|format!("读取 UIA 控件树失败：{e}"))?;
    let mut remaining=700usize;
    let mut windows=Vec::new();
    if let Ok(first)=walker.get_first_child(&root) {
        let mut current=Some(first);
        while let Some(element)=current {
            if remaining==0 { break; }
            if element.get_process_id().ok().map(|pid|process_ids.contains(&pid)).unwrap_or(false) {
                windows.push(windows_node(&walker,&element,0,&mut remaining));
            }
            current=walker.get_next_sibling(&element).ok();
        }
    }
    Ok(serde_json::json!({"platform":"windows_x64","processIds":process_ids,"remainingNodeBudget":remaining,"windows":windows,
        "privacy":"Names of text controls and list items are redacted. Message body values are never returned."}))
}

#[cfg(target_os = "windows")]
fn windows_node(
    walker:&uiautomation::UITreeWalker,
    element:&uiautomation::UIElement,
    depth:usize,
    remaining:&mut usize,
)->serde_json::Value {
    if *remaining==0 { return serde_json::json!({"truncated":true}); }
    *remaining-=1;
    let control_type=element.get_control_type().ok().map(|v|format!("{v:?}")).unwrap_or_default();
    let safe_label=windows_control_type_may_expose_name(&control_type);
    let mut node=serde_json::json!({
        "controlType":control_type,
        "className":element.get_classname().unwrap_or_default().chars().take(120).collect::<String>(),
        "automationId":element.get_automation_id().unwrap_or_default().chars().take(120).collect::<String>(),
        "processId":element.get_process_id().ok(),
        "enabled":element.is_enabled().ok(),
        "offscreen":element.is_offscreen().ok(),
        "keyboardFocusable":element.is_keyboard_focusable().ok(),
        "hasKeyboardFocus":element.has_keyboard_focus().ok(),
        "runtimeId":element.get_runtime_id().ok()
    });
    if safe_label {
        node["name"]=serde_json::Value::String(element.get_name().unwrap_or_default().chars().take(120).collect());
    }
    if depth<8 && *remaining>0 {
        let mut children=Vec::new();
        if let Ok(first)=walker.get_first_child(element) {
            let mut current=Some(first);
            while let Some(child)=current {
                if *remaining==0 { break; }
                children.push(windows_node(walker,&child,depth+1,remaining));
                current=walker.get_next_sibling(&child).ok();
            }
        }
        node["children"]=serde_json::Value::Array(children);
    }
    node
}

#[cfg(not(any(target_os = "macos",target_os = "windows")))]
pub fn wechat_process_ids() -> Result<Vec<u32>,String> {
    Ok(Vec::new())
}

#[cfg(not(any(target_os = "macos",target_os = "windows")))]
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    Err("当前平台不支持微信桌面辅助功能树读取".to_owned())
}


#[cfg(target_os = "macos")]
fn macos_role_may_expose_label(role:Option<&str>)->bool {
    matches!(role,Some(
        "AXApplication"|"AXWindow"|"AXButton"|"AXTextField"|"AXComboBox"|
        "AXTabGroup"|"AXTab"|"AXToolbar"|"AXMenuButton"|"AXCheckBox"|
        "AXRadioButton"|"AXPopUpButton"|"AXOutline"|"AXTable"|"AXScrollArea"
    ))
}

#[cfg(target_os = "windows")]
fn windows_control_type_may_expose_name(control_type:&str)->bool {
    matches!(control_type,
        "Window"|"Button"|"Edit"|"ComboBox"|"Tab"|"TabItem"|"MenuItem"|
        "CheckBox"|"RadioButton"|"ToolBar"|"StatusBar"|"MenuBar"|"TitleBar")
}

#[cfg(all(test,target_os = "macos"))]
mod macos_privacy_tests {
    use super::macos_role_may_expose_label;
    #[test]
    fn static_text_and_unknown_roles_never_expose_labels() {
        assert!(!macos_role_may_expose_label(Some("AXStaticText")));
        assert!(!macos_role_may_expose_label(Some("AXGroup")));
        assert!(!macos_role_may_expose_label(None));
    }
    #[test]
    fn button_and_window_labels_remain_useful_for_calibration() {
        assert!(macos_role_may_expose_label(Some("AXButton")));
        assert!(macos_role_may_expose_label(Some("AXWindow")));
    }

    /// Local calibration probe: run with `--ignored --nocapture` on the
    /// development Mac while WeChat is open to inspect the metadata-only tree.
    #[test]
    #[ignore = "requires local WeChat and Accessibility permission"]
    fn dump_local_wechat_tree_for_calibration() {
        match super::inspect_tree() {
            Ok(tree) => println!("{}", serde_json::to_string_pretty(&tree).unwrap_or_default()),
            Err(error) => panic!("accessibility inspection failed: {error}"),
        }
    }
}

#[cfg(all(test,target_os = "windows"))]
mod windows_privacy_tests {
    use super::windows_control_type_may_expose_name;
    #[test]
    fn text_and_list_item_names_are_redacted() {
        assert!(!windows_control_type_may_expose_name("Text"));
        assert!(!windows_control_type_may_expose_name("ListItem"));
        assert!(!windows_control_type_may_expose_name("Document"));
    }
    #[test]
    fn action_control_names_remain_available_for_calibration() {
        assert!(windows_control_type_may_expose_name("Button"));
        assert!(windows_control_type_may_expose_name("Edit"));
    }
}
