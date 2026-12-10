# Builds the voxnexus-mt translation engine (vendored, MIT) as static
# libraries that Sagar links into its Rust backend. Only the engine library
# and the llama.cpp/ggml core it needs are built: no tools, servers, tests,
# network code or GPU backends. The model file itself is never bundled; the
# user downloads or imports it in Settings → Providers.
cmake_minimum_required(VERSION 3.14)
project(sagar_voxnexus C CXX)

set(VOXNEXUS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../vendor/voxnexus-mt.cpp")

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_COMMON OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_TOOLS OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_SERVER OFF CACHE BOOL "" FORCE)
set(LLAMA_BUILD_APP OFF CACHE BOOL "" FORCE)
set(LLAMA_OPENSSL OFF CACHE BOOL "" FORCE)
set(LLAMA_CURL OFF CACHE BOOL "" FORCE)
# Portable CPU code: release builds run on other people's machines.
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)

# MSVC proper (not clang-cl) on ARM64 has no -march, so ggml refuses to
# configure unless GGML_NATIVE=ON, which probes the *build* machine's CPU.
# Pin the probe results to a baseline every Windows 11 ARM PC supports
# (Snapdragon 8cx and later: dotprod, no SVE/SME/i8mm) so a build on a CI
# runner with SVE does not crash on users' Snapdragon laptops.
if(MSVC AND NOT CMAKE_C_COMPILER_ID STREQUAL "Clang"
   AND (CMAKE_GENERATOR_PLATFORM MATCHES "^[Aa][Rr][Mm]64$"
        OR CMAKE_SYSTEM_PROCESSOR MATCHES "^([Aa][Rr][Mm]64|aarch64)$"))
    set(GGML_NATIVE ON CACHE BOOL "" FORCE)
    set(GGML_MACHINE_SUPPORTS_dotprod TRUE CACHE INTERNAL "")
    set(GGML_MACHINE_SUPPORTS_fma TRUE CACHE INTERNAL "")
    set(GGML_MACHINE_SUPPORTS_i8mm FALSE CACHE INTERNAL "")
    set(GGML_MACHINE_SUPPORTS_sve FALSE CACHE INTERNAL "")
    set(GGML_MACHINE_SUPPORTS_sme FALSE CACHE INTERNAL "")
endif()
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_METAL OFF CACHE BOOL "" FORCE)
set(GGML_BLAS OFF CACHE BOOL "" FORCE)
set(GGML_CUDA OFF CACHE BOOL "" FORCE)
set(GGML_VULKAN OFF CACHE BOOL "" FORCE)
set(GGML_BACKEND_DL OFF CACHE BOOL "" FORCE)
set(GGML_CPU_ALL_VARIANTS OFF CACHE BOOL "" FORCE)

add_subdirectory("${VOXNEXUS_DIR}" llama.cpp EXCLUDE_FROM_ALL)

add_library(voxnexus-mt STATIC
    "${VOXNEXUS_DIR}/tools/voxnexus-mt/voxnexus-mt.cpp"
    "${VOXNEXUS_DIR}/tools/voxnexus-mt/voxnexus-mt.h")
target_include_directories(voxnexus-mt PUBLIC "${VOXNEXUS_DIR}/tools/voxnexus-mt")
target_link_libraries(voxnexus-mt PUBLIC llama PRIVATE ggml)
target_compile_features(voxnexus-mt PRIVATE cxx_std_17)

# One target that builds the engine and everything it links.
add_custom_target(sagar_voxnexus ALL DEPENDS voxnexus-mt llama ggml ggml-base ggml-cpu)
