fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=ui/llm-manager.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("ui/llm-manager.ico").set("ProductName", "LLM Manager").set("FileDescription", "LLM Manager");
        resource.compile().unwrap();
    }
}
