fn main() {
    if let Err(error) = kova_gui::app::run() {
        eprintln!("kova: {error}");
        std::process::exit(1);
    }
}
