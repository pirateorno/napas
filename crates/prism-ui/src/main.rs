#[cfg(not(target_os = "android"))]
fn main() {
    prism_ui::run();
}

#[cfg(target_os = "android")]
fn main() {}
