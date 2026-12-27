# POSIX sh locale and Wayland IME defaults for Caracal guest sessions
if [ -n "${CARACAL_LOCALE:-}" ] && command -v locale >/dev/null 2>&1; then
    _caracal_target_norm=$(printf '%s' "${CARACAL_LOCALE}" | tr '[:upper:]' '[:lower:]' | tr -d '-')
    if locale -a 2>/dev/null | tr '[:upper:]' '[:lower:]' | tr -d '-' | grep -qx "${_caracal_target_norm}"; then
        LANG="${CARACAL_LOCALE}"
        LC_CTYPE="${CARACAL_LOCALE}"
        export LANG LC_CTYPE
    fi
    unset _caracal_target_norm
fi

LANG="${LANG:-C.UTF-8}"
LC_CTYPE="${LC_CTYPE:-C.UTF-8}"
GTK_IM_MODULE="${GTK_IM_MODULE:-wayland}"
QT_IM_MODULE="${QT_IM_MODULE:-wayland}"
SDL_IM_MODULE="${SDL_IM_MODULE:-wayland}"
GLFW_IM_MODULE="${GLFW_IM_MODULE:-wayland}"
ELECTRON_OZONE_PLATFORM_HINT="${ELECTRON_OZONE_PLATFORM_HINT:-wayland}"

export LANG LC_CTYPE
export GTK_IM_MODULE QT_IM_MODULE SDL_IM_MODULE GLFW_IM_MODULE ELECTRON_OZONE_PLATFORM_HINT
