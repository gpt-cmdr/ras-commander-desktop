//! Gives the program file its icon and its name in Windows.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("FileDescription", "RAS Commander Desktop")
        .set("ProductName", "RAS Commander Desktop")
        .compile()
        .expect("the program's icon could not be built in");
}
