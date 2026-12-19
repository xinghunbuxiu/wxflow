#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--wechat-key-helper") {
        std::process::exit(wxflow_desktop_lib::run_key_helper_cli(&args[1..]));
    }
    wxflow_desktop_lib::run();
}
