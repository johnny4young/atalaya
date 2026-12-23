fn main() {
    println!("cargo:rerun-if-changed=../../assets/atalaya.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../assets/atalaya.ico")
        .set("ProductName", "Atalaya")
        .set("FileDescription", "Atalaya")
        .compile()
        .expect("the icon goes into the program");
}
