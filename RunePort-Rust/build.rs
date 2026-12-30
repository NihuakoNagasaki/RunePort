fn main() {
    println!("cargo:rerun-if-changed=assets/runeport.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/runeport.ico")
        .set("ProductName", "RunePort")
        .set("FileDescription", "RunePort")
        .compile()
        .unwrap();
}
