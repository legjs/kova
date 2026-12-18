fn main() {
    if let Err(error) = gitwho_gui::app::run() {
        eprintln!("kova: {error}");
        std::process::exit(1);
    }
}
