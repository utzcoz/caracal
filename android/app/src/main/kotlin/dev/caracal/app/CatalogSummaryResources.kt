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
        "mousepad" to R.string.catalog_summary_mousepad,
        "vscode" to R.string.catalog_summary_vscode,
        "vim" to R.string.catalog_summary_vim,
        "neovim" to R.string.catalog_summary_neovim,
        "emacs" to R.string.catalog_summary_emacs,
        "geany" to R.string.catalog_summary_geany,
        "meld" to R.string.catalog_summary_meld,
        "gitg" to R.string.catalog_summary_gitg,
        "gitk" to R.string.catalog_summary_gitk,
        "sqlitebrowser" to R.string.catalog_summary_sqlitebrowser,
        "zeal" to R.string.catalog_summary_zeal,
        "codeblocks" to R.string.catalog_summary_codeblocks,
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
        "epiphany-browser" to R.string.catalog_summary_epiphany_browser,
        "thunderbird" to R.string.catalog_summary_thunderbird,
        "claws-mail" to R.string.catalog_summary_claws_mail,
        "filezilla" to R.string.catalog_summary_filezilla,
        "remmina" to R.string.catalog_summary_remmina,
        "tigervnc-viewer" to R.string.catalog_summary_tigervnc_viewer,
        "transmission-gtk" to R.string.catalog_summary_transmission_gtk,
        "qbittorrent" to R.string.catalog_summary_qbittorrent,
        "liferea" to R.string.catalog_summary_liferea,
        "wireshark" to R.string.catalog_summary_wireshark,
        "nmap" to R.string.catalog_summary_nmap,
        "dino-im" to R.string.catalog_summary_dino_im,
        "libreoffice" to R.string.catalog_summary_libreoffice,
        "abiword" to R.string.catalog_summary_abiword,
        "gnumeric" to R.string.catalog_summary_gnumeric,
        "evince" to R.string.catalog_summary_evince,
        "xournalpp" to R.string.catalog_summary_xournalpp,
        "lyx" to R.string.catalog_summary_lyx,
        "scribus" to R.string.catalog_summary_scribus,
        "gnucash" to R.string.catalog_summary_gnucash,
        "homebank" to R.string.catalog_summary_homebank,
        "calibre" to R.string.catalog_summary_calibre,
        "keepassxc" to R.string.catalog_summary_keepassxc,
        "zim" to R.string.catalog_summary_zim,
        "cherrytree" to R.string.catalog_summary_cherrytree,
        "goldendict-ng" to R.string.catalog_summary_goldendict_ng,
        "gimp" to R.string.catalog_summary_gimp,
        "inkscape" to R.string.catalog_summary_inkscape,
        "blender" to R.string.catalog_summary_blender,
        "darktable" to R.string.catalog_summary_darktable,
        "rawtherapee" to R.string.catalog_summary_rawtherapee,
        "mypaint" to R.string.catalog_summary_mypaint,
        "dia" to R.string.catalog_summary_dia,
        "shotwell" to R.string.catalog_summary_shotwell,
        "librecad" to R.string.catalog_summary_librecad,
        "freecad" to R.string.catalog_summary_freecad,
        "openscad" to R.string.catalog_summary_openscad,
        "fontforge" to R.string.catalog_summary_fontforge,
        "vlc" to R.string.catalog_summary_vlc,
        "mpv" to R.string.catalog_summary_mpv,
        "audacity" to R.string.catalog_summary_audacity,
        "ardour" to R.string.catalog_summary_ardour,
        "lmms" to R.string.catalog_summary_lmms,
        "mixxx" to R.string.catalog_summary_mixxx,
        "strawberry" to R.string.catalog_summary_strawberry,
        "handbrake" to R.string.catalog_summary_handbrake,
        "obs-studio" to R.string.catalog_summary_obs_studio,
        "shotcut" to R.string.catalog_summary_shotcut,
        "octave" to R.string.catalog_summary_octave,
        "stellarium" to R.string.catalog_summary_stellarium,
        "wxmaxima" to R.string.catalog_summary_wxmaxima,
        "kicad" to R.string.catalog_summary_kicad,
        "supertuxkart" to R.string.catalog_summary_supertuxkart,
        "wesnoth" to R.string.catalog_summary_wesnoth,
        "luanti" to R.string.catalog_summary_luanti,
        "gnome-mines" to R.string.catalog_summary_gnome_mines,
        "tuxpaint" to R.string.catalog_summary_tuxpaint,
        "scummvm" to R.string.catalog_summary_scummvm,
        "box64" to R.string.catalog_summary_box64,
        "wine" to R.string.catalog_summary_wine,
    )

internal val LICENSE_SUMMARY_RES: Map<String, Int> =
    mapOf(
        "caracal" to R.string.license_desc_caracal,
        "androidx-jetpack" to R.string.license_desc_androidx_jetpack,
        "material3-compose" to R.string.license_desc_material3_compose,
        "google-litert" to R.string.license_desc_google_litert,
        "quicksrnet-small" to R.string.license_desc_quicksrnet_small,
        "kotlin-stdlib" to R.string.license_desc_kotlin_stdlib,
        "rust-libc" to R.string.license_desc_rust_libc,
        "wayland-rs" to R.string.license_desc_wayland_rs,
        "rust-core-crates" to R.string.license_desc_rust_core_crates,
        "rust-parsing-crates" to R.string.license_desc_rust_parsing_crates,
        "debian-base" to R.string.license_desc_debian_base,
        "mesa-3d" to R.string.license_desc_mesa_3d,
        "wayland-xwayland" to R.string.license_desc_wayland_xwayland,
        "pulseaudio" to R.string.license_desc_pulseaudio,
    )
