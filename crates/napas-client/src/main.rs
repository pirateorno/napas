#[cfg(not(target_os = "android"))]
fn main() {
    napas_client::run();
}

#[cfg(target_os = "android")]
fn main() {}
