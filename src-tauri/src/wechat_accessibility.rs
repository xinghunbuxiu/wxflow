//! Read-only accessibility-tree diagnostics for the official WeChat desktop app.
//! Message values are deliberately excluded; only control metadata is returned.

#[cfg(target_os = "macos")]
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    use axuielement::AXUIElement;
    if !axuielement::prelude::is_process_trusted() {
        return Err("macOS Accessibility permission is not granted to wxflow".to_owned());
    }
    let output=std::process::Command::new("pgrep").args(["-x","WeChat"]).output()
        .map_err(|e|format!("无法查询 WeChat 进程：{e}"))?;
    if !output.status.success() {
        return Err("未检测到 WeChat 桌面进程，请先打开官方微信".to_owned());
    }
    let pid=String::from_utf8_lossy(&output.stdout).lines().next()
        .ok_or_else(||"WeChat 进程号为空".to_owned())?.trim().parse::<i32>()
        .map_err(|e|format!("WeChat 进程号无效：{e}"))?;
    let app=AXUIElement::from_pid(pid).ok_or_else(||"无法创建 WeChat 辅助功能对象".to_owned())?;
    app.set_timeout(1.0).map_err(|e|format!("设置辅助功能超时失败：{e}"))?;
    let mut remaining=500usize;
    let tree=macos_node(&app,0,&mut remaining);
    Ok(serde_json::json!({"platform":"macos","processId":pid,"remainingNodeBudget":remaining,"tree":tree,
        "privacy":"Control metadata only; AXValue and message body values are intentionally omitted."}))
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
        .map(|value|value.chars().take(180).collect::<String>());
    let mut node=serde_json::Map::new();
    for (key,attribute) in [
        ("role","AXRole"),("subrole","AXSubrole"),("title","AXTitle"),
        ("description","AXDescription"),("identifier","AXIdentifier"),("help","AXHelp")
    ] {
        if let Some(value)=read(attribute) { node.insert(key.to_owned(),serde_json::Value::String(value)); }
    }
    if depth<7 && *remaining>0 {
        if let Ok(children)=element.children() {
            let mut items=Vec::new();
            for child in children.into_iter().take(40) {
                if *remaining==0 { break; }
                items.push(macos_node(&child,depth+1,remaining));
            }
            node.insert("children".to_owned(),serde_json::Value::Array(items));
        }
    }
    serde_json::Value::Object(node)
}

#[cfg(target_os = "windows")]
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    use uiautomation::{UIAutomation,UIElement,UITreeWalker};
    let automation=UIAutomation::new().map_err(|e|format!("初始化 Windows UI Automation 失败：{e}"))?;
    let root=automation.get_root_element().map_err(|e|format!("读取桌面 UI 根节点失败：{e}"))?;
    let walker=automation.get_control_view_walker().map_err(|e|format!("读取 UIA 控件树失败：{e}"))?;
    let mut remaining=500usize;
    let mut windows=Vec::new();
    if let Ok(first)=walker.get_first_child(&root) {
        let mut current=Some(first);
        while let Some(element)=current {
            if remaining==0 { break; }
            let name=element.get_name().unwrap_or_default();
            let class_name=element.get_classname().unwrap_or_default();
            if name.to_lowercase().contains("wechat") || name.contains("微信")
                || class_name.to_lowercase().contains("wechat") {
                windows.push(windows_node(&walker,&element,0,&mut remaining));
            }
            current=walker.get_next_sibling(&element).ok();
        }
    }
    Ok(serde_json::json!({"platform":"windows_x64","remainingNodeBudget":remaining,"windows":windows,
        "privacy":"Control names and classes only; message body values are intentionally omitted."}))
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
    let mut node=serde_json::json!({
        "name":element.get_name().unwrap_or_default().chars().take(180).collect::<String>(),
        "className":element.get_classname().unwrap_or_default().chars().take(180).collect::<String>()
    });
    if depth<7 && *remaining>0 {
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
pub fn inspect_tree() -> Result<serde_json::Value,String> {
    Err("当前平台不支持微信桌面辅助功能树读取".to_owned())
}
