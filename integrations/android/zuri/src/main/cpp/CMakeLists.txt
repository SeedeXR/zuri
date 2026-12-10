# The JNI shim (zuri_jni.c), linked with the runtime's archive for the ABI being built, which
# scripts/build-android.sh puts in zuri/libs/<ABI>/ with zuri.h (not committed).
cmake_minimum_required(VERSION 3.22.1)
project(zuri_jni C CXX)

set(LIBS ${CMAKE_CURRENT_SOURCE_DIR}/../../../libs)
add_library(zuri STATIC IMPORTED)
set_target_properties(zuri PROPERTIES IMPORTED_LOCATION ${LIBS}/${ANDROID_ABI}/libzuri.a)

add_library(zuri_jni SHARED zuri_jni.c)
target_include_directories(zuri_jni PRIVATE ${LIBS}/include)
target_link_libraries(zuri_jni zuri log m)
# (Linked as C++, so Luau's C++ library comes in; pages of 16 KB, as Android 15 devices need.)
set_target_properties(zuri_jni PROPERTIES LINKER_LANGUAGE CXX)
target_link_options(zuri_jni PRIVATE -Wl,-z,max-page-size=16384)
