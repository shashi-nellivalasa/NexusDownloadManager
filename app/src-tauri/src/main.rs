//! Nexus desktop entry point (Tauri 2).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    nexus_app_lib::run();
}
