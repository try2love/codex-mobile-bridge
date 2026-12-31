cmake_minimum_required(VERSION 3.5)
project(bridge_cloud)
set(CMAKE_CXX_STANDARD 17)
if(DEFINED ENV{CMB_CLOUD_LIBRARY})
  set(CMB_CLOUD_LIBRARY "$ENV{CMB_CLOUD_LIBRARY}")
endif()
if(NOT DEFINED CMB_CLOUD_LIBRARY OR NOT EXISTS "${CMB_CLOUD_LIBRARY}")
  message(FATAL_ERROR "Build the OHOS Rust cloud library and set CMB_CLOUD_LIBRARY first")
endif()
add_library(cmb_cloud STATIC IMPORTED)
set_target_properties(cmb_cloud PROPERTIES IMPORTED_LOCATION "${CMB_CLOUD_LIBRARY}")
add_library(bridge_cloud SHARED bridge_cloud.cpp)
target_link_libraries(bridge_cloud PUBLIC cmb_cloud libace_napi.z.so libasset_ndk.z.so)
get_filename_component(CLOUD_DIR "${CMB_CLOUD_LIBRARY}" DIRECTORY)
if(EXISTS "${CLOUD_DIR}/libsherpa-onnx-c-api.so")
  foreach(name sherpa-onnx-c-api onnxruntime)
    add_library(${name} SHARED IMPORTED)
    set_target_properties(${name} PROPERTIES IMPORTED_LOCATION "${CLOUD_DIR}/lib${name}.so")
    target_link_libraries(bridge_cloud PUBLIC ${name})
  endforeach()
endif()

# Rust is statically linked into this N-API module. Only registration is public;
# exporting its internals prevents the linker from discarding unused code.
set_target_properties(bridge_cloud PROPERTIES
    LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/exports.map"
    LINK_FLAGS "-Wl,--version-script=${CMAKE_CURRENT_SOURCE_DIR}/exports.map -Wl,--gc-sections"
    LINK_FLAGS_RELEASE "-Wl,-s")
