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
    COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${RUST_TARGET_DIR}"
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
