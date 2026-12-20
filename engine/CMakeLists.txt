cmake_minimum_required(VERSION 3.16)
project(strust_engine LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

enable_testing()

include_directories(${CMAKE_CURRENT_SOURCE_DIR}/include)

add_executable(gpu_duty_limiter_test tests/core/gpu_duty_limiter_test.cpp)
add_test(NAME gpu_duty_limiter_test COMMAND gpu_duty_limiter_test)

add_executable(minicpm5_router_test tests/core/minicpm5_router_test.cpp)
add_test(NAME minicpm5_router_test COMMAND minicpm5_router_test)

add_executable(minicpm5_config_test tests/core/minicpm5_config_test.cpp)
add_test(NAME minicpm5_config_test COMMAND minicpm5_config_test)
