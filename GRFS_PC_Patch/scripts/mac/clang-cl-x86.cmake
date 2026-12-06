# CMake toolchain: 32-bit Windows (MSVC ABI) from macOS with clang-cl + lld-link and xwin's CRT/SDK.
# Used by build_asi.sh; needs `source scripts/mac/env.sh` first (GRFS_MD = space-free _MacDev path).
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_VERSION 10.0)
set(CMAKE_SYSTEM_PROCESSOR X86)

if(NOT DEFINED ENV{GRFS_MD})
    message(FATAL_ERROR "Run `source GRFS_PC_Patch/scripts/mac/env.sh` before configuring.")
endif()
set(_grfs_xwin "$ENV{GRFS_MD}/xwin")
set(_grfs_llvm "$ENV{GRFS_MD}/llvm/bin")
set(_grfs_arch x86)

set(CMAKE_C_COMPILER "${_grfs_llvm}/clang-cl")
set(CMAKE_CXX_COMPILER "${_grfs_llvm}/clang-cl")
set(CMAKE_C_COMPILER_TARGET i686-pc-windows-msvc)
set(CMAKE_CXX_COMPILER_TARGET i686-pc-windows-msvc)
set(CMAKE_LINKER "${_grfs_llvm}/lld-link")
set(CMAKE_AR "${_grfs_llvm}/llvm-lib")
set(CMAKE_RC_COMPILER "${_grfs_llvm}/llvm-rc")
set(CMAKE_MT "${_grfs_llvm}/llvm-mt")

set(_grfs_inc "/imsvc ${_grfs_xwin}/crt/include /imsvc ${_grfs_xwin}/sdk/include/ucrt /imsvc ${_grfs_xwin}/sdk/include/um /imsvc ${_grfs_xwin}/sdk/include/shared")
set(CMAKE_C_FLAGS_INIT "${_grfs_inc}")
set(CMAKE_CXX_FLAGS_INIT "${_grfs_inc}")
set(CMAKE_RC_FLAGS_INIT "/C 65001 /I ${_grfs_xwin}/crt/include /I ${_grfs_xwin}/sdk/include/ucrt /I ${_grfs_xwin}/sdk/include/um /I ${_grfs_xwin}/sdk/include/shared")

set(_grfs_lib "/libpath:${_grfs_xwin}/crt/lib/${_grfs_arch} /libpath:${_grfs_xwin}/sdk/lib/um/${_grfs_arch} /libpath:${_grfs_xwin}/sdk/lib/ucrt/${_grfs_arch}")
set(CMAKE_EXE_LINKER_FLAGS_INIT "${_grfs_lib}")
set(CMAKE_SHARED_LINKER_FLAGS_INIT "${_grfs_lib}")
set(CMAKE_MODULE_LINKER_FLAGS_INIT "${_grfs_lib}")

# xwin ships the release CRT only (no msvcrtd.lib/libcmtd.lib): keep CMake's checks off Debug.
set(CMAKE_TRY_COMPILE_CONFIGURATION Release)

set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
