# KDE Plasma 6 Wayland session defaults for Caracal
export XDG_CURRENT_DESKTOP="${XDG_CURRENT_DESKTOP:-KDE}"
export XDG_SESSION_DESKTOP="${XDG_SESSION_DESKTOP:-KDE}"
export XDG_SESSION_TYPE="${XDG_SESSION_TYPE:-wayland}"
export KDE_SESSION_VERSION="${KDE_SESSION_VERSION:-6}"
export KDE_FULL_SESSION="${KDE_FULL_SESSION:-true}"
export QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-wayland}"
export QT_QPA_PLATFORMTHEME="${QT_QPA_PLATFORMTHEME:-kde}"
export QT_STYLE_OVERRIDE="${QT_STYLE_OVERRIDE:-breeze}"
export QT_WAYLAND_DISABLE_WINDOWDECORATION="${QT_WAYLAND_DISABLE_WINDOWDECORATION:-0}"
export PLASMA_USE_QT_SCALING="${PLASMA_USE_QT_SCALING:-1}"
_caracal_bus_sock="${XDG_RUNTIME_DIR:-/run/user/1000}/bus"
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ -S "${_caracal_bus_sock}" ]; then
    export DBUS_SESSION_BUS_ADDRESS="unix:path=${_caracal_bus_sock}"
fi
unset _caracal_bus_sock
export QTWEBENGINE_DISABLE_SANDBOX="${QTWEBENGINE_DISABLE_SANDBOX:-1}"
if [ -f /usr/share/vulkan/icd.d/virtio_icd.json ]; then
    export QTWEBENGINE_CHROMIUM_FLAGS="${QTWEBENGINE_CHROMIUM_FLAGS:---no-sandbox --no-zygote --disable-gpu-sandbox}"
else
    export QTWEBENGINE_CHROMIUM_FLAGS="${QTWEBENGINE_CHROMIUM_FLAGS:---no-sandbox --no-zygote --disable-gpu-sandbox --disable-gpu --disable-gpu-compositing}"
fi
