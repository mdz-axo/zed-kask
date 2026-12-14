# CTest script-mode Nightly client for canonical zed-kask validation.
# Inputs arrive from dogfood-almost-green.sh; no source checkout or update is
# performed, and no submission occurs without ALMOST_GREEN_SUBMIT_URL.
cmake_minimum_required(VERSION 3.20)

# Capture the credential only for submit headers, then remove it from the
# environment before any update/build/test child can inherit it.
set(KASK_CTEST_BEARER_TOKEN "")
if(NOT "$ENV{ALMOST_GREEN_SUBMIT_URL}" STREQUAL "")
  set(KASK_CTEST_BEARER_TOKEN "$ENV{ALMOST_GREEN_BEARER_TOKEN}")
endif()
unset(ENV{ALMOST_GREEN_BEARER_TOKEN})

set_property(GLOBAL PROPERTY KASK_NIGHTLY_FAILED FALSE)
function(mark_failed)
  set_property(GLOBAL PROPERTY KASK_NIGHTLY_FAILED TRUE)
endfunction()

function(submit_part part)
  if("$ENV{ALMOST_GREEN_SUBMIT_URL}" STREQUAL "")
    return()
  endif()
  set(arguments PARTS "${part}" RETURN_VALUE result CAPTURE_CMAKE_ERROR error)
  if(NOT "${KASK_CTEST_BEARER_TOKEN}" STREQUAL "")
    list(APPEND arguments HTTPHEADER "Authorization: Bearer ${KASK_CTEST_BEARER_TOKEN}")
  endif()
  ctest_submit(${arguments})
  if(NOT result EQUAL 0 OR NOT error EQUAL 0)
    mark_failed()
  endif()
endfunction()

# The local regression harness includes these helpers without starting a
# Nightly run. Normal adapter execution leaves this variable unset.
if(KASK_CTEST_HELPERS_ONLY)
  return()
endif()

foreach(required IN ITEMS
    KASK_CTEST_SOURCE_DIR
    KASK_CTEST_BINARY_DIR
    KASK_CTEST_BUILD_COMMAND
    KASK_CTEST_TEST_COMMAND)
  if("$ENV{${required}}" STREQUAL "")
    message(FATAL_ERROR "missing required environment input: ${required}")
  endif()
endforeach()

set(CTEST_SOURCE_DIRECTORY "$ENV{KASK_CTEST_SOURCE_DIR}")
set(CTEST_BINARY_DIRECTORY "$ENV{KASK_CTEST_BINARY_DIR}")
set(CTEST_NIGHTLY_START_TIME "01:00:00 UTC")
set(CTEST_BUILD_NAME "zed-kask-nightly")
cmake_host_system_information(RESULT CTEST_SITE QUERY HOSTNAME)

# CTest 4.2.3 records the checked-out revision with this variable. The newer
# ctest_update(VERSION_ONLY) argument is intentionally not required here.
set(CTEST_UPDATE_VERSION_ONLY TRUE)
find_package(Git REQUIRED)
set(CTEST_UPDATE_COMMAND "${GIT_EXECUTABLE}")

file(MAKE_DIRECTORY "${CTEST_BINARY_DIRECTORY}")
set(build_driver "${CTEST_BINARY_DIRECTORY}/kask-build-driver.cmake")
set(test_driver "${CTEST_BINARY_DIRECTORY}/kask-test-driver.cmake")

# Bracket writes preserve the runtime environment lookups. Command overrides
# therefore cannot inject CMake syntax into the generated drivers.
file(WRITE "${build_driver}" [=[
unset(ENV{ALMOST_GREEN_BEARER_TOKEN})
execute_process(
  COMMAND bash -c "$ENV{KASK_CTEST_BUILD_COMMAND}"
  WORKING_DIRECTORY "$ENV{KASK_CTEST_SOURCE_DIR}"
  RESULT_VARIABLE result
)
if(NOT result EQUAL 0)
  message(FATAL_ERROR "canonical Build command failed with exit ${result}")
endif()
]=])
file(WRITE "${test_driver}" [=[
unset(ENV{ALMOST_GREEN_BEARER_TOKEN})
execute_process(
  COMMAND bash -c "$ENV{KASK_CTEST_TEST_COMMAND}"
  WORKING_DIRECTORY "$ENV{KASK_CTEST_SOURCE_DIR}"
  RESULT_VARIABLE result
)
if(NOT result EQUAL 0)
  message(FATAL_ERROR "canonical Test command failed with exit ${result}")
endif()
]=])
file(WRITE "${CTEST_BINARY_DIRECTORY}/CTestTestfile.cmake"
  "add_test(kask-canonical-validation \"${CMAKE_COMMAND}\" -P \"${test_driver}\")\n")
set(CTEST_BUILD_COMMAND "\"${CMAKE_COMMAND}\" -P \"${build_driver}\"")

if(NOT "$ENV{ALMOST_GREEN_SUBMIT_URL}" STREQUAL "")
  set(CTEST_SUBMIT_URL "$ENV{ALMOST_GREEN_SUBMIT_URL}")
endif()

ctest_start(Nightly)

ctest_update(RETURN_VALUE update_result CAPTURE_CMAKE_ERROR update_error)
if(update_result LESS 0 OR NOT update_error EQUAL 0)
  mark_failed()
endif()
submit_part(Update)

ctest_build(RETURN_VALUE build_result CAPTURE_CMAKE_ERROR build_error)
if(NOT build_result EQUAL 0 OR NOT build_error EQUAL 0)
  mark_failed()
endif()
submit_part(Build)

ctest_test(RETURN_VALUE test_result CAPTURE_CMAKE_ERROR test_error)
if(NOT test_result EQUAL 0 OR NOT test_error EQUAL 0)
  mark_failed()
endif()
submit_part(Test)
submit_part(Done)

get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(failed)
  cmake_language(EXIT 1)
endif()
