//! Read-only: prints the tweaks this machine supports and their live values.
fn main() {
    for t in ferrum_core::tweaks::discover(std::path::Path::new("/")) {
        println!("{:<24} {:<12} {:?}", t.id, t.current().as_str(), t.values);
    }
}
