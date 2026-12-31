package dev.caracal.app

import android.content.Context
import java.io.IOException

internal enum class LicenseCategory(val label: String) {
    ALL("All"),
    CARACAL("Caracal"),
    ANDROID("Android & Jetpack"),
    RUST("Native Runtime"),
    LINUX("Linux & Graphics"),
}

internal enum class LicenseTextId {
    CARACAL_APACHE_WITH_NOTICE,
    APACHE_2_0,
    MIT,
    BSD_3_CLAUSE,
    APACHE_OR_MIT,
    UNLICENSE_OR_MIT,
    UNICODE_3_0,
    DEBIAN_NOTICE,
    LGPL_2_1_NOTICE,
}

internal data class LicenseEntry(
    val id: String,
    val name: String,
    val componentSummary: String,
    val category: LicenseCategory,
    val spdxId: String,
    val copyright: String,
    val homepageUrl: String,
    val licenseTextId: LicenseTextId,
)

internal object LicenseRepository {
    const val CARACAL_ID = "caracal"
    private const val APACHE_ASSET_PATH = "licenses/APACHE-2.0.txt"
    private const val NOTICE_ASSET_PATH = "licenses/NOTICE.txt"

    private val ENTRIES: List<LicenseEntry> =
        listOf(
            LicenseEntry(
                id = CARACAL_ID,
                name = "Caracal Desktop Runtime",
                componentSummary =
                    "Android workspace host, Wayland compositor, syscall runtime, and GPU isolation layer.",
                category = LicenseCategory.CARACAL,
                spdxId = "Apache-2.0",
                copyright = "Caracal Contributors",
                homepageUrl = "https://github.com/utzcoz/caracal",
                licenseTextId = LicenseTextId.CARACAL_APACHE_WITH_NOTICE,
            ),
            LicenseEntry(
                id = "caracal-shim",
                name = "Caracal Guest IPC Shim",
                componentSummary =
                    "Optional host-side no_std compatibility library for SysV IPC " +
                        "and SCM_CREDENTIALS (no longer injected by default).",
                category = LicenseCategory.CARACAL,
                spdxId = "MIT OR Apache-2.0",
                copyright = "Caracal Contributors",
                homepageUrl = "https://github.com/utzcoz/caracal/tree/main/crates/caracal-shim",
                licenseTextId = LicenseTextId.APACHE_OR_MIT,
            ),
            LicenseEntry(
                id = "androidx-jetpack",
                name = "AndroidX & Jetpack Compose",
                componentSummary =
                    "Core AndroidX runtime, lifecycle, activity, and Compose UI foundation libraries.",
                category = LicenseCategory.ANDROID,
                spdxId = "Apache-2.0",
                copyright = "The Android Open Source Project",
                homepageUrl = "https://developer.android.com/jetpack",
                licenseTextId = LicenseTextId.APACHE_2_0,
            ),
            LicenseEntry(
                id = "material3-compose",
                name = "Material Components for Compose",
                componentSummary =
                    "Material 3 Expressive components, icons, and adaptive window layout utilities.",
                category = LicenseCategory.ANDROID,
                spdxId = "Apache-2.0",
                copyright = "The Android Open Source Project",
                homepageUrl = "https://m3.material.io",
                licenseTextId = LicenseTextId.APACHE_2_0,
            ),
            LicenseEntry(
                id = "google-litert",
                name = "Google AI Edge LiteRT",
                componentSummary =
                    "On-device machine learning runtime used for optional neural window upscaling.",
                category = LicenseCategory.ANDROID,
                spdxId = "Apache-2.0",
                copyright = "Google LLC",
                homepageUrl = "https://ai.google.dev/edge/litert",
                licenseTextId = LicenseTextId.APACHE_2_0,
            ),
            LicenseEntry(
                id = "quicksrnet-small",
                name = "QuickSRNetSmall Super-Resolution Model",
                componentSummary =
                    "Compact 4x single-image super-resolution neural model bundled for window upscaling.",
                category = LicenseCategory.ANDROID,
                spdxId = "BSD-3-Clause",
                copyright = "Qualcomm Innovation Center / AIMET Model Zoo Contributors",
                homepageUrl = "https://github.com/quic/aimet-model-zoo",
                licenseTextId = LicenseTextId.BSD_3_CLAUSE,
            ),
            LicenseEntry(
                id = "kotlin-stdlib",
                name = "Kotlin Standard Library",
                componentSummary = "Core Kotlin runtime library and language support utilities.",
                category = LicenseCategory.ANDROID,
                spdxId = "Apache-2.0",
                copyright = "JetBrains s.r.o. and Kotlin Programming Language contributors",
                homepageUrl = "https://kotlinlang.org",
                licenseTextId = LicenseTextId.APACHE_2_0,
            ),
            LicenseEntry(
                id = "rust-libc",
                name = "libc (Rust FFI Bindings)",
                componentSummary = "Raw platform C library bindings used across Caracal's native runtime.",
                category = LicenseCategory.RUST,
                spdxId = "MIT OR Apache-2.0",
                copyright = "The Rust Project Developers",
                homepageUrl = "https://github.com/rust-lang/libc",
                licenseTextId = LicenseTextId.APACHE_OR_MIT,
            ),
            LicenseEntry(
                id = "wayland-rs",
                name = "wayland-rs",
                componentSummary =
                    "Pure-Rust Wayland libraries: wayland-server, wayland-client, wayland-backend, " +
                        "wayland-protocols, wayland-scanner, and wayland-sys.",
                category = LicenseCategory.RUST,
                spdxId = "MIT",
                copyright = "Victor Berger and wayland-rs contributors",
                homepageUrl = "https://github.com/Smithay/wayland-rs",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "rust-core-crates",
                name = "Rust Runtime Support Crates",
                componentSummary =
                    "Supporting native crates: rustix, bitflags, smallvec, errno, " +
                        "downcast-rs, and linux-raw-sys.",
                category = LicenseCategory.RUST,
                spdxId = "MIT OR Apache-2.0",
                copyright = "Respective crate authors",
                homepageUrl = "https://crates.io",
                licenseTextId = LicenseTextId.APACHE_OR_MIT,
            ),
            LicenseEntry(
                id = "rust-parsing-crates",
                name = "memchr & quick-xml",
                componentSummary =
                    "Fast byte searching and XML protocol parsing crates used during build and runtime.",
                category = LicenseCategory.RUST,
                spdxId = "MIT / Unlicense",
                copyright = "Andrew Gallant and quick-xml contributors",
                homepageUrl = "https://crates.io",
                licenseTextId = LicenseTextId.UNLICENSE_OR_MIT,
            ),
            LicenseEntry(
                id = "unicode-ident",
                name = "unicode-ident",
                componentSummary =
                    "Unicode identifier classification tables used during procedural macro compilation.",
                category = LicenseCategory.RUST,
                spdxId = "(MIT OR Apache-2.0) AND Unicode-3.0",
                copyright = "David Tolnay & Unicode, Inc.",
                homepageUrl = "https://github.com/dtolnay/unicode-ident",
                licenseTextId = LicenseTextId.UNICODE_3_0,
            ),
            LicenseEntry(
                id = "musl-libc",
                name = "musl libc",
                componentSummary =
                    "Lightweight C standard library statically linked into standalone Linux guest helpers.",
                category = LicenseCategory.RUST,
                spdxId = "MIT",
                copyright = "Rich Felker and musl contributors",
                homepageUrl = "https://musl.libc.org",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "debian-base",
                name = "Debian 13 (trixie) Base System",
                componentSummary =
                    "Downloaded root filesystem providing the standard GNU/Linux userland " +
                        "and APT package ecosystem.",
                category = LicenseCategory.LINUX,
                spdxId = "DFSG (GPL / LGPL / MIT / BSD)",
                copyright = "Software in the Public Interest, Inc. & Debian Contributors",
                homepageUrl = "https://www.debian.org",
                licenseTextId = LicenseTextId.DEBIAN_NOTICE,
            ),
            LicenseEntry(
                id = "mesa-3d",
                name = "Mesa 3D Graphics Library (Zink & Venus)",
                componentSummary = "Open-source Vulkan and OpenGL driver stack for Linux desktop rendering.",
                category = LicenseCategory.LINUX,
                spdxId = "MIT",
                copyright = "Mesa 3D Contributors",
                homepageUrl = "https://www.mesa3d.org",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "virglrenderer",
                name = "virglrenderer (Venus vtest Server)",
                componentSummary = "Virtual 3D Vulkan command transport and render server for Mesa Venus.",
                category = LicenseCategory.LINUX,
                spdxId = "MIT",
                copyright = "Red Hat, Inc., Collabora Ltd., Google LLC, and virglrenderer contributors",
                homepageUrl = "https://gitlab.freedesktop.org/virgl/virglrenderer",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "libdrm",
                name = "libdrm",
                componentSummary = "Core Direct Rendering Manager headers and static support library.",
                category = LicenseCategory.LINUX,
                spdxId = "MIT",
                copyright = "Direct Rendering Manager contributors",
                homepageUrl = "https://dri.freedesktop.org/libdrm/",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "libepoxy",
                name = "libepoxy",
                componentSummary = "EGL and OpenGL function pointer dispatch library linked statically.",
                category = LicenseCategory.LINUX,
                spdxId = "MIT",
                copyright = "Intel Corporation and libepoxy contributors",
                homepageUrl = "https://github.com/anholt/libepoxy",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "wayland-xwayland",
                name = "Wayland & XWayland",
                componentSummary = "Display protocol definitions and X11 compatibility server.",
                category = LicenseCategory.LINUX,
                spdxId = "MIT",
                copyright = "Wayland & X.Org Contributors",
                homepageUrl = "https://wayland.freedesktop.org",
                licenseTextId = LicenseTextId.MIT,
            ),
            LicenseEntry(
                id = "pulseaudio",
                name = "PulseAudio Sound Server",
                componentSummary = "Linux audio routing client protocol and configuration templates.",
                category = LicenseCategory.LINUX,
                spdxId = "LGPL-2.1-or-later",
                copyright = "PulseAudio Contributors",
                homepageUrl = "https://www.freedesktop.org/wiki/Software/PulseAudio/",
                licenseTextId = LicenseTextId.LGPL_2_1_NOTICE,
            ),
        )

    fun allEntries(): List<LicenseEntry> = ENTRIES

    fun filterEntries(
        entries: List<LicenseEntry>,
        category: LicenseCategory,
        query: String,
    ): List<LicenseEntry> {
        val needle = query.trim().lowercase()
        return entries.filter { entry ->
            val categoryOk = category == LicenseCategory.ALL || entry.category == category
            val queryOk =
                needle.isEmpty() ||
                    entry.name.lowercase().contains(needle) ||
                    entry.componentSummary.lowercase().contains(needle) ||
                    entry.spdxId.lowercase().contains(needle) ||
                    entry.copyright.lowercase().contains(needle)
            categoryOk && queryOk
        }
    }

    fun loadLicenseText(context: Context, textId: LicenseTextId): String =
        when (textId) {
            LicenseTextId.CARACAL_APACHE_WITH_NOTICE ->
                "${loadNoticeText(context)}\n\n--- APACHE LICENSE 2.0 ---\n\n${readApacheLicense(context)}"
            LicenseTextId.APACHE_2_0 -> readApacheLicense(context)
            LicenseTextId.MIT -> MIT_LICENSE_TEXT
            LicenseTextId.BSD_3_CLAUSE -> BSD_3_CLAUSE_LICENSE_TEXT
            LicenseTextId.APACHE_OR_MIT ->
                "This software is dual-licensed under either the MIT License or the Apache License, " +
                    "Version 2.0, at your option.\n\n" +
                    "--- MIT LICENSE ---\n\n$MIT_LICENSE_TEXT\n\n" +
                    "--- APACHE LICENSE 2.0 ---\n\n${readApacheLicense(context)}"
            LicenseTextId.UNLICENSE_OR_MIT -> UNLICENSE_AND_MIT_TEXT
            LicenseTextId.UNICODE_3_0 -> UNICODE_3_0_NOTICE_TEXT
            LicenseTextId.DEBIAN_NOTICE -> DEBIAN_NOTICE_TEXT
            LicenseTextId.LGPL_2_1_NOTICE -> LGPL_2_1_NOTICE_TEXT
        }

    fun loadNoticeText(context: Context): String =
        try {
            context.assets.open(NOTICE_ASSET_PATH).bufferedReader(Charsets.UTF_8).use { it.readText() }
        } catch (_: IOException) {
            NOTICE_FALLBACK_TEXT
        }

    private fun readApacheLicense(context: Context): String =
        try {
            context.assets.open(APACHE_ASSET_PATH).bufferedReader(Charsets.UTF_8).use { it.readText() }
        } catch (_: IOException) {
            APACHE_FALLBACK_TEXT
        }

    private val MIT_LICENSE_TEXT =
        """
        MIT License

        Permission is hereby granted, free of charge, to any person obtaining a copy
        of this software and associated documentation files (the "Software"), to deal
        in the Software without restriction, including without limitation the rights
        to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
        copies of the Software, and to permit persons to whom the Software is
        furnished to do so, subject to the following conditions:

        The above copyright notice and this permission notice shall be included in all
        copies or substantial portions of the Software.

        THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
        IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
        FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
        AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
        LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
        OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
        SOFTWARE.
        """
            .trimIndent()

    private val BSD_3_CLAUSE_LICENSE_TEXT =
        """
        BSD 3-Clause License

        Redistribution and use in source and binary forms, with or without
        modification, are permitted provided that the following conditions are met:

        1. Redistributions of source code must retain the above copyright notice, this
           list of conditions and the following disclaimer.

        2. Redistributions in binary form must reproduce the above copyright notice,
           this list of conditions and the following disclaimer in the documentation
           and/or other materials provided with the distribution.

        3. Neither the name of the copyright holder nor the names of its
           contributors may be used to endorse or promote products derived from
           this software without specific prior written permission.

        THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
        AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
        IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
        DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
        FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
        DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
        SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
        CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
        OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
        OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
        """
            .trimIndent()

    private val UNLICENSE_AND_MIT_TEXT =
        """
        Selected crates in this group are offered under your choice of the Unlicense
        (public domain dedication) or the MIT License.

        --- UNLICENSE ---

        This is free and unencumbered software released into the public domain.
        Anyone is free to copy, modify, publish, use, compile, sell, or distribute
        this software, either in source code form or as a compiled binary, for any
        purpose, commercial or non-commercial, and by any means.

        THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
        IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
        FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.

        --- MIT LICENSE ---

        $MIT_LICENSE_TEXT
        """
            .trimIndent()

    private val UNICODE_3_0_NOTICE_TEXT =
        """
        Unicode License v3 (SPDX: Unicode-3.0)

        The unicode-ident crate is dual-licensed under MIT OR Apache-2.0 for code,
        and its generated Unicode property tables are licensed under Unicode-3.0.

        Full text: https://www.unicode.org/license.txt
        Repository: https://github.com/dtolnay/unicode-ident
        """
            .trimIndent()

    private val DEBIAN_NOTICE_TEXT =
        """
        Debian 13 (trixie/slim) is downloaded separately during first-run setup and
        remains governed by the Debian Free Software Guidelines (DFSG).

        Each installed Debian package carries its own upstream license terms,
        copyright holders, and notices under the standard path inside your Linux
        environment:

            /usr/share/doc/<package-name>/copyright

        Source packages corresponding to installed Debian software can be retrieved
        from the official Debian repositories (https://packages.debian.org/trixie/)
        or via APT when deb-src entries are enabled.
        """
            .trimIndent()

    private val LGPL_2_1_NOTICE_TEXT =
        """
        GNU Lesser General Public License, Version 2.1 or later (LGPL-2.1-or-later)

        PulseAudio client libraries and protocol components included inside the
        Debian environment are licensed under the GNU Lesser General Public License,
        Version 2.1 or (at your option) any later version, as published by the Free
        Software Foundation.

        This library is distributed in the hope that it will be useful, but WITHOUT
        ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
        FITNESS FOR A PARTICULAR PURPOSE.

        The complete license text and corresponding source code information are
        available inside the Linux environment at:

            /usr/share/common-licenses/LGPL-2.1
            /usr/share/doc/pulseaudio/copyright

        Upstream source code is published at:
            https://www.freedesktop.org/wiki/Software/PulseAudio/
        """
            .trimIndent()

    private val NOTICE_FALLBACK_TEXT =
        """
        Caracal Desktop Runtime
        Copyright Caracal Contributors

        Licensed under the Apache License, Version 2.0 (see APACHE-2.0.txt).
        Third-party notices: see NOTICE in https://github.com/utzcoz/caracal
        """
            .trimIndent()

    private val APACHE_FALLBACK_TEXT =
        """
        Licensed under the Apache License, Version 2.0 (the "License");
        you may not use this file except in compliance with the License.
        You may obtain a copy of the License at:

            http://www.apache.org/licenses/LICENSE-2.0

        Unless required by applicable law or agreed to in writing, software
        distributed under the License is distributed on an "AS IS" BASIS,
        WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
        See the License for the specific language governing permissions and
        limitations under the License.
        """
            .trimIndent()
}
