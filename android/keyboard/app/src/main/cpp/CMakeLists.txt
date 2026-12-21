cmake_minimum_required(VERSION 3.22.1)
project("tlm_neon" LANGUAGES CXX)

add_library(tlm_neon SHARED tlm_neon.cpp)
target_compile_features(tlm_neon PRIVATE cxx_std_17)
target_compile_options(tlm_neon PRIVATE -O3 -fno-math-errno -ffp-contract=fast -fno-exceptions -fno-rtti)

if(ANDROID_ABI STREQUAL "armeabi-v7a")
    target_compile_options(tlm_neon PRIVATE -mfpu=neon)
endif()

find_library(log-lib log)
target_link_libraries(tlm_neon ${log-lib})
