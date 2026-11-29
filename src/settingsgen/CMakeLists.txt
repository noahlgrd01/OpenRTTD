# settingsgen is implemented in Rust (rust/openrttd/src/bin/settingsgen.rs); it is built together with the
# Rust crate (cmake/Rust.cmake), which provides SETTINGSGEN_EXECUTABLE.
add_dependencies(tools openrttd_rust_build)
