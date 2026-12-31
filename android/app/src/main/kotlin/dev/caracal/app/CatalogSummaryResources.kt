package dev.caracal.app

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource

internal fun localizedAppSummary(context: Context, app: CatalogManager.CatalogApp): String {
    val resId = CATALOG_SUMMARY_RES[app.id] ?: return app.summary
    return context.getString(resId)
}

@Composable
internal fun localizedAppSummary(app: CatalogManager.CatalogApp): String {
    val resId = CATALOG_SUMMARY_RES[app.id] ?: return app.summary
    return stringResource(resId)
}

internal fun localizedLicenseSummary(context: Context, entry: LicenseEntry): String {
    val resId = LICENSE_SUMMARY_RES[entry.id] ?: return entry.componentSummary
    return context.getString(resId)
}

@Composable
internal fun localizedLicenseSummary(entry: LicenseEntry): String {
    val resId = LICENSE_SUMMARY_RES[entry.id] ?: return entry.componentSummary
    return stringResource(resId)
}

internal val CATALOG_SUMMARY_RES: Map<String, Int> =
    mapOf(
        "kde-plasma-desktop" to R.string.catalog_summary_kde_plasma_desktop,
        "konsole" to R.string.catalog_summary_konsole,
        "dolphin" to R.string.catalog_summary_dolphin,
        "kate" to R.string.catalog_summary_kate,
        "okular" to R.string.catalog_summary_okular,
        "gwenview" to R.string.catalog_summary_gwenview,
        "ark" to R.string.catalog_summary_ark,
        "kcalc" to R.string.catalog_summary_kcalc,
        "filelight" to R.string.catalog_summary_filelight,
        "kdenlive" to R.string.catalog_summary_kdenlive,
        "krita" to R.string.catalog_summary_krita,
        "elisa" to R.string.catalog_summary_elisa,
        "yakuake" to R.string.catalog_summary_yakuake,
        "kdiff3" to R.string.catalog_summary_kdiff3,
        "krusader" to R.string.catalog_summary_krusader,
        "kdevelop" to R.string.catalog_summary_kdevelop,
        "digikam" to R.string.catalog_summary_digikam,
        "falkon" to R.string.catalog_summary_falkon,
        "foot" to R.string.catalog_summary_foot,
        "kwrite" to R.string.catalog_summary_kwrite,
        "vscode" to R.string.catalog_summary_vscode,
        "vim" to R.string.catalog_summary_vim,
        "neovim" to R.string.catalog_summary_neovim,
        "featherpad" to R.string.catalog_summary_featherpad,
        "micro" to R.string.catalog_summary_micro,
        "kompare" to R.string.catalog_summary_kompare,
        "kmplot" to R.string.catalog_summary_kmplot,
        "gitk" to R.string.catalog_summary_gitk,
        "sqlitebrowser" to R.string.catalog_summary_sqlitebrowser,
        "zeal" to R.string.catalog_summary_zeal,
        "kcachegrind" to R.string.catalog_summary_kcachegrind,
        "qtcreator" to R.string.catalog_summary_qtcreator,
        "git" to R.string.catalog_summary_git,
        "gh" to R.string.catalog_summary_gh,
        "tmux" to R.string.catalog_summary_tmux,
        "fish" to R.string.catalog_summary_fish,
        "htop" to R.string.catalog_summary_htop,
        "btop" to R.string.catalog_summary_btop,
        "gdb" to R.string.catalog_summary_gdb,
        "cmake" to R.string.catalog_summary_cmake,
        "chromium" to R.string.catalog_summary_chromium,
        "firefox-esr" to R.string.catalog_summary_firefox_esr,
        "konversation" to R.string.catalog_summary_konversation,
        "thunderbird" to R.string.catalog_summary_thunderbird,
        "kget" to R.string.catalog_summary_kget,
        "mc" to R.string.catalog_summary_mc,
        "krdc" to R.string.catalog_summary_krdc,
        "tigervnc-viewer" to R.string.catalog_summary_tigervnc_viewer,
        "transmission-qt" to R.string.catalog_summary_transmission_qt,
        "qbittorrent" to R.string.catalog_summary_qbittorrent,
        "marble" to R.string.catalog_summary_marble,
        "wireshark" to R.string.catalog_summary_wireshark,
        "nmap" to R.string.catalog_summary_nmap,
        "kalzium" to R.string.catalog_summary_kalzium,
        "libreoffice" to R.string.catalog_summary_libreoffice,
        "calligrawords" to R.string.catalog_summary_calligrawords,
        "calligrasheets" to R.string.catalog_summary_calligrasheets,
        "qpdfview" to R.string.catalog_summary_qpdfview,
        "ghostwriter" to R.string.catalog_summary_ghostwriter,
        "lyx" to R.string.catalog_summary_lyx,
        "scribus" to R.string.catalog_summary_scribus,
        "skrooge" to R.string.catalog_summary_skrooge,
        "texstudio" to R.string.catalog_summary_texstudio,
        "calibre" to R.string.catalog_summary_calibre,
        "keepassxc" to R.string.catalog_summary_keepassxc,
        "kcharselect" to R.string.catalog_summary_kcharselect,
        "plasma-systemmonitor" to R.string.catalog_summary_plasma_systemmonitor,
        "goldendict-ng" to R.string.catalog_summary_goldendict_ng,
        "kolourpaint" to R.string.catalog_summary_kolourpaint,
        "karbon" to R.string.catalog_summary_karbon,
        "blender" to R.string.catalog_summary_blender,
        "lximage-qt" to R.string.catalog_summary_lximage_qt,
        "nomacs" to R.string.catalog_summary_nomacs,
        "haruna" to R.string.catalog_summary_haruna,
        "qmmp" to R.string.catalog_summary_qmmp,
        "kid3-qt" to R.string.catalog_summary_kid3_qt,
        "librecad" to R.string.catalog_summary_librecad,
        "freecad" to R.string.catalog_summary_freecad,
        "openscad" to R.string.catalog_summary_openscad,
        "rosegarden" to R.string.catalog_summary_rosegarden,
        "vlc" to R.string.catalog_summary_vlc,
        "mpv" to R.string.catalog_summary_mpv,
        "kwave" to R.string.catalog_summary_kwave,
        "ardour" to R.string.catalog_summary_ardour,
        "lmms" to R.string.catalog_summary_lmms,
        "mixxx" to R.string.catalog_summary_mixxx,
        "strawberry" to R.string.catalog_summary_strawberry,
        "mkvtoolnix-gui" to R.string.catalog_summary_mkvtoolnix_gui,
        "obs-studio" to R.string.catalog_summary_obs_studio,
        "shotcut" to R.string.catalog_summary_shotcut,
        "octave" to R.string.catalog_summary_octave,
        "stellarium" to R.string.catalog_summary_stellarium,
        "cantor" to R.string.catalog_summary_cantor,
        "labplot" to R.string.catalog_summary_labplot,
        "supertuxkart" to R.string.catalog_summary_supertuxkart,
        "wesnoth" to R.string.catalog_summary_wesnoth,
        "luanti" to R.string.catalog_summary_luanti,
        "kmines" to R.string.catalog_summary_kmines,
        "tuxpaint" to R.string.catalog_summary_tuxpaint,
        "scummvm" to R.string.catalog_summary_scummvm,
        "box64" to R.string.catalog_summary_box64,
        "wine" to R.string.catalog_summary_wine,
        "lark" to R.string.catalog_summary_lark,
        "wechat" to R.string.catalog_summary_wechat,
        "qq" to R.string.catalog_summary_qq,
    )

internal val LICENSE_SUMMARY_RES: Map<String, Int> =
    mapOf(
        "caracal" to R.string.license_desc_caracal,
        "caracal-shim" to R.string.license_desc_caracal_shim,
        "androidx-jetpack" to R.string.license_desc_androidx_jetpack,
        "material3-compose" to R.string.license_desc_material3_compose,
        "google-litert" to R.string.license_desc_google_litert,
        "quicksrnet-small" to R.string.license_desc_quicksrnet_small,
        "kotlin-stdlib" to R.string.license_desc_kotlin_stdlib,
        "rust-libc" to R.string.license_desc_rust_libc,
        "wayland-rs" to R.string.license_desc_wayland_rs,
        "rust-core-crates" to R.string.license_desc_rust_core_crates,
        "rust-parsing-crates" to R.string.license_desc_rust_parsing_crates,
        "unicode-ident" to R.string.license_desc_unicode_ident,
        "musl-libc" to R.string.license_desc_musl_libc,
        "debian-base" to R.string.license_desc_debian_base,
        "mesa-3d" to R.string.license_desc_mesa_3d,
        "virglrenderer" to R.string.license_desc_virglrenderer,
        "libdrm" to R.string.license_desc_libdrm,
        "libepoxy" to R.string.license_desc_libepoxy,
        "wayland-xwayland" to R.string.license_desc_wayland_xwayland,
        "pulseaudio" to R.string.license_desc_pulseaudio,
    )
