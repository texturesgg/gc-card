# Drop-in CMake package config for prebuilt gc-card C release archives.
#
# Usage:
#   list(APPEND CMAKE_PREFIX_PATH "/path/to/gc-card-c-<target>")
#   find_package(GcCard REQUIRED)
#   target_link_libraries(my_app PRIVATE GcCard::static)  # or GcCard::shared

get_filename_component(_gc_root "${CMAKE_CURRENT_LIST_DIR}/../../.." ABSOLUTE)

if(NOT TARGET GcCard::static)
    if(WIN32 AND MSVC)
        set(_gc_static_lib "${_gc_root}/lib/gc_card.lib")
    else()
        set(_gc_static_lib "${_gc_root}/lib/libgc_card.a")
    endif()
    if(EXISTS "${_gc_static_lib}")
        add_library(GcCard::static STATIC IMPORTED)
        set_target_properties(GcCard::static PROPERTIES
            IMPORTED_LOCATION "${_gc_static_lib}"
            INTERFACE_INCLUDE_DIRECTORIES "${_gc_root}/include"
            INTERFACE_COMPILE_DEFINITIONS "GC_CARD_STATIC"
        )
        if(WIN32)
            set_property(TARGET GcCard::static APPEND PROPERTY INTERFACE_LINK_LIBRARIES ws2_32 userenv bcrypt ntdll)
        else()
            set_property(TARGET GcCard::static APPEND PROPERTY INTERFACE_LINK_LIBRARIES pthread dl m)
        endif()
    endif()
endif()

if(NOT TARGET GcCard::shared)
    if(WIN32 AND MSVC)
        set(_gc_shared_lib "${_gc_root}/lib/gc_card.dll")
        set(_gc_import_lib "${_gc_root}/lib/gc_card.dll.lib")
    elseif(APPLE)
        set(_gc_shared_lib "${_gc_root}/lib/libgc_card.dylib")
    else()
        set(_gc_shared_lib "${_gc_root}/lib/libgc_card.so")
    endif()
    if(EXISTS "${_gc_shared_lib}")
        add_library(GcCard::shared SHARED IMPORTED)
        set_target_properties(GcCard::shared PROPERTIES
            IMPORTED_LOCATION "${_gc_shared_lib}"
            INTERFACE_INCLUDE_DIRECTORIES "${_gc_root}/include"
        )
        if(DEFINED _gc_import_lib AND EXISTS "${_gc_import_lib}")
            set_target_properties(GcCard::shared PROPERTIES IMPORTED_IMPLIB "${_gc_import_lib}")
        endif()
    endif()
endif()

if(NOT TARGET GcCard::GcCard)
    if(TARGET GcCard::static)
        add_library(GcCard::GcCard ALIAS GcCard::static)
    elseif(TARGET GcCard::shared)
        add_library(GcCard::GcCard ALIAS GcCard::shared)
    endif()
endif()

unset(_gc_root)
unset(_gc_static_lib)
unset(_gc_shared_lib)
unset(_gc_import_lib)
