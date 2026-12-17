use napas_discord::{SessionKeyring, TransportConfig};
use zeroize::Zeroizing;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, profile] if command == "save" => {
            let keyring = SessionKeyring::new(profile)?;
            let secret = Zeroizing::new(rpassword::prompt_password(
                "Loopback Authorization value: ",
            )?);
            keyring.save(&secret)?;
            println!("Saved to the system keyring.");
        }
        [command, path] if command == "check" => {
            TransportConfig::from_env_file(path)?;
            println!("Loopback configuration is valid.");
        }
        _ => return Err("usage: session_keyring save <profile> | check <env-file>".into()),
    }
    Ok(())
}
