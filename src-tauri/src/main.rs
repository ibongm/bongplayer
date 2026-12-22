// No console window behind the program.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    bongplayer_lib::run()
}
