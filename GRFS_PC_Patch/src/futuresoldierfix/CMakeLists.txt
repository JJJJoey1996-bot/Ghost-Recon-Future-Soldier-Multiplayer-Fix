cmake_minimum_required(VERSION 3.25)
project(FutureSoldierFix LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_C_STANDARD 17)

set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

# Zycore
file(GLOB_RECURSE ZYCORE_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/external/zydis/dependencies/zycore/src/*.c"
)
add_library(zycore STATIC ${ZYCORE_SOURCES})
target_compile_definitions(zycore PUBLIC ZYCORE_STATIC_BUILD)
target_include_directories(zycore PUBLIC
    "${CMAKE_CURRENT_SOURCE_DIR}/external/zydis/dependencies/zycore/include"
)

# Zydis
file(GLOB ZYDIS_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/external/zydis/src/*.c"
)
add_library(zydis STATIC ${ZYDIS_SOURCES})
target_link_libraries(zydis PUBLIC zycore)
target_compile_definitions(zydis PUBLIC ZYDIS_STATIC_BUILD)
target_include_directories(zydis PUBLIC
    "${CMAKE_CURRENT_SOURCE_DIR}/external/zydis/include"
    "${CMAKE_CURRENT_SOURCE_DIR}/external/zydis/src"
)

# SafetyHook (Windows x86)
set(SAFETYHOOK_SOURCES
    external/safetyhook/src/allocator.cpp
    external/safetyhook/src/easy.cpp
    external/safetyhook/src/inline_hook.cpp
    external/safetyhook/src/mid_hook.cpp
    external/safetyhook/src/os.windows.cpp
    external/safetyhook/src/utility.cpp
    external/safetyhook/src/vmt_hook.cpp
)

add_library(FutureSoldierFix SHARED
    src/dllmain.cpp
    src/system_fixes.cpp
    src/unlocks.cpp
    src/gyro_aim.cpp
    src/cutscene_skip.cpp
    src/resources/version.rc
    ${SAFETYHOOK_SOURCES}
)

set_target_properties(FutureSoldierFix PROPERTIES
    PREFIX ""
    SUFFIX ".asi"
    OUTPUT_NAME "FutureSoldierFix"
)

target_include_directories(FutureSoldierFix PRIVATE
    src
    src/resources
    external/spdlog/include
    external/inipp
    external/safetyhook/include
)

target_link_libraries(FutureSoldierFix PRIVATE zydis user32 hid setupapi ws2_32 iphlpapi)
target_compile_definitions(FutureSoldierFix PRIVATE NOMINMAX=1 WIN32_LEAN_AND_MEAN)

if(MSVC)
    target_compile_options(FutureSoldierFix PRIVATE /utf-8 /EHsc)
    target_compile_options(zycore PRIVATE /utf-8)
    target_compile_options(zydis PRIVATE /utf-8)
    target_link_options(FutureSoldierFix PRIVATE $<$<CONFIG:Release>:/OPT:REF /OPT:ICF>)
endif()
