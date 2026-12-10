# The runtime as a shared library, libzuri.so, for dart:ffi: the Android library's archive for this
# ABI (scripts/build-android.sh puts it in integrations/android/zuri/libs) linked whole, every
# zuri_* function kept for the lookups.
cmake_minimum_required(VERSION 3.22.1)
project(zuri C CXX)

set(LIBS ${CMAKE_CURRENT_SOURCE_DIR}/../../android/zuri/libs)
add_library(zuri SHARED zuri.c)
target_link_libraries(zuri -Wl,--whole-archive ${LIBS}/${ANDROID_ABI}/libzuri.a -Wl,--no-whole-archive log m)
# (Linked as C++, so Luau's C++ library comes in; pages of 16 KB, as Android 15 devices need.)
set_target_properties(zuri PROPERTIES LINKER_LANGUAGE CXX)
target_link_options(zuri PRIVATE -Wl,-z,max-page-size=16384)
