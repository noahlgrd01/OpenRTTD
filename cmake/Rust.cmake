# Build the OpenRTTD Rust crate (rust/openrttd) with cargo and expose it as the
# imported static library target `openrttd::rust`, linked into openttd_lib.

find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{CARGO_HOME}/bin" "$ENV{HOME}/.cargo/bin" REQUIRED)

set(RUST_SOURCE_DIR "${CMAKE_SOURCE_DIR}/rust")
set(RUST_TARGET_DIR "${CMAKE_BINARY_DIR}/rust-target")

if(CMAKE_BUILD_TYPE MATCHES "^(Debug)$" OR NOT CMAKE_BUILD_TYPE)
    set(RUST_PROFILE_ARG "")
    set(RUST_PROFILE_DIR "debug")
else()
    set(RUST_PROFILE_ARG "--release")
    set(RUST_PROFILE_DIR "release")
endif()

# Link time optimisation across Rust and C++: the C++ objects and the Rust static library are LLVM bitcode, optimised
# together when linking with the lld of the Rust toolchain (its LLVM reads the bitcode of both compilers). The calls
# between both languages, many of them in hot loops, can then be inlined. This needs clang for the C++ code.
set(RUST_EXTRA_ENV "")
if(OPTION_RUST_CROSS_LTO)
    if(NOT CMAKE_CXX_COMPILER_ID MATCHES "Clang")
        message(FATAL_ERROR "OPTION_RUST_CROSS_LTO needs clang as C++ compiler (CXX=clang++)")
    endif()
    find_program(RUSTC_EXECUTABLE rustc HINTS "$ENV{CARGO_HOME}/bin" "$ENV{HOME}/.cargo/bin" REQUIRED)
    execute_process(COMMAND "${RUSTC_EXECUTABLE}" --print sysroot OUTPUT_VARIABLE RUST_SYSROOT OUTPUT_STRIP_TRAILING_WHITESPACE)
    execute_process(COMMAND "${RUSTC_EXECUTABLE}" -vV OUTPUT_VARIABLE RUSTC_VERSION_INFO)
    string(REGEX MATCH "host: ([^\n]+)" _ "${RUSTC_VERSION_INFO}")
    set(RUST_HOST_TRIPLE "${CMAKE_MATCH_1}")
    set(RUST_LLD "${RUST_SYSROOT}/lib/rustlib/${RUST_HOST_TRIPLE}/bin/gcc-ld/ld.lld")
    if(NOT EXISTS "${RUST_LLD}")
        message(FATAL_ERROR "OPTION_RUST_CROSS_LTO needs the lld of the Rust toolchain, not found at ${RUST_LLD}")
    endif()
    add_compile_options(-flto=thin)
    add_link_options(-flto=thin "--ld-path=${RUST_LLD}")
    set(RUST_EXTRA_ENV "RUSTFLAGS=-Clinker-plugin-lto")
    message(STATUS "Rust cross-language LTO with ${RUST_LLD}")
endif()

set(RUST_BIN_DIR "${RUST_TARGET_DIR}/${RUST_PROFILE_DIR}")
set(RUST_STATIC_LIB "${RUST_BIN_DIR}/${CMAKE_STATIC_LIBRARY_PREFIX}openrttd${CMAKE_STATIC_LIBRARY_SUFFIX}")

# Build tools implemented in Rust (binaries of the openrttd crate).
set(SETTINGSGEN_EXECUTABLE "${RUST_BIN_DIR}/settingsgen${CMAKE_EXECUTABLE_SUFFIX}")
set(STRGEN_EXECUTABLE "${RUST_BIN_DIR}/strgen${CMAKE_EXECUTABLE_SUFFIX}")

file(GLOB_RECURSE RUST_SOURCES CONFIGURE_DEPENDS
    "${RUST_SOURCE_DIR}/openrttd/*.rs"
    "${RUST_SOURCE_DIR}/*.toml"
)
# Headers read by the crate's build script.
list(APPEND RUST_SOURCES
    "${CMAKE_SOURCE_DIR}/src/saveload/saveload.h"
    "${CMAKE_SOURCE_DIR}/src/table/control_codes.h"
)

add_custom_command(
    OUTPUT "${RUST_STATIC_LIB}"
    BYPRODUCTS "${SETTINGSGEN_EXECUTABLE}" "${STRGEN_EXECUTABLE}"
    COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${RUST_TARGET_DIR}" ${RUST_EXTRA_ENV}
            "${CARGO_EXECUTABLE}" build ${RUST_PROFILE_ARG} --manifest-path "${RUST_SOURCE_DIR}/Cargo.toml" -p openrttd
    DEPENDS ${RUST_SOURCES}
    WORKING_DIRECTORY "${RUST_SOURCE_DIR}"
    COMMENT "Building OpenRTTD Rust crate (${RUST_PROFILE_DIR})"
    USES_TERMINAL
)
add_custom_target(openrttd_rust_build DEPENDS "${RUST_STATIC_LIB}")

add_library(openrttd_rust STATIC IMPORTED GLOBAL)
set_target_properties(openrttd_rust PROPERTIES IMPORTED_LOCATION "${RUST_STATIC_LIB}")
add_dependencies(openrttd_rust openrttd_rust_build)
# System libraries used by Rust crates (liblzma-sys links the system liblzma through pkg-config).
# LibLZMA is searched later in the configuration, hence the generator expression.
set(RUST_LZMA_LIB "$<IF:$<TARGET_EXISTS:LibLZMA::LibLZMA>,LibLZMA::LibLZMA,lzma>")

if(UNIX)
    set_property(TARGET openrttd_rust PROPERTY INTERFACE_LINK_LIBRARIES ${RUST_LZMA_LIB} Threads::Threads ${CMAKE_DL_LIBS} m)
elseif(WIN32)
    set_property(TARGET openrttd_rust PROPERTY INTERFACE_LINK_LIBRARIES ${RUST_LZMA_LIB} ws2_32 userenv ntdll bcrypt)
endif()
add_library(openrttd::rust ALIAS openrttd_rust)
