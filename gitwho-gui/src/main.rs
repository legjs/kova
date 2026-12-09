fn main() {
    if let Err(error) = gitwho_gui::app::run() {
        eprintln!("gitwho: {error}");
        std::process::exit(1);
    }
}
