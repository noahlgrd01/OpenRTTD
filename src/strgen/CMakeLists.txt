# The strgen tool is implemented in Rust (rust/openrttd/src/bin/strgen.rs); it is built together with the
# Rust crate (cmake/Rust.cmake), which provides STRGEN_EXECUTABLE. strgen_base.cpp is still used by the game
# for the translations of game scripts.
add_dependencies(tools openrttd_rust_build)

if(OPTION_TOOLS_ONLY)
    return()
endif()

# Source Files
add_files(strgen_base.cpp)

# Header Files
add_files(strgen.h)
