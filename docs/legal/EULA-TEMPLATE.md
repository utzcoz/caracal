# End User License Agreement Template (Counsel Review Required)

> **Draft Notice:** This template is provided for legal counsel review before commercial
> distribution. Replace bracketed placeholders (`[Company Name]`, `[Product Name]`,
> `[Jurisdiction]`, `[Effective Date]`) prior to publication.

**Effective Date:** `[Effective Date]`  
**Provider:** `[Company Name]`

## 1. Open-Source License Relationship

Core Caracal source code is licensed under the **Apache License, Version 2.0** (`LICENSE`), and
`crates/caracal-shim` is dual-licensed under `MIT OR Apache-2.0`. Nothing in this Agreement
limits rights granted under those open-source licenses or third-party notices listed in `NOTICE`.
Additional commercial terms apply only to `[Product Name]` branding, proprietary add-ons, hosted
services, or support agreements offered separately by `[Company Name]`.

## 2. Third-Party Linux & External Software

Caracal enables users to download and run third-party Debian packages, open-source applications,
and optional user-confirmed external `.deb` installers. Third-party software is licensed directly
by its respective copyright holders and is **not** sublicensed or endorsed by `[Company Name]`.
Users are responsible for complying with third-party license agreements and terms of service.

## 3. Execution Isolation & Security Notice

- **Default runtime (`TraceboxBackend`, Tier 0):** Runs Linux applications on the host Android
  kernel without root using `ptrace`, `seccomp-BPF`, and kernel Landlock confinement. While
  engineered for defense-in-depth, Tier 0 is **not** a hardware virtual machine against malicious
  software exploiting host kernel vulnerabilities.
- **Optional virtualization (`AvfBackend`, Tier 2):** Where supported and enabled by device
  privileges, provides hypervisor isolation via Android Virtualization Framework.

Users assume responsibility for reviewing the trustworthiness of third-party `.deb` packages and
Linux applications they choose to install.

## 4. Export Control & Cryptography

`[Product Name]` includes cryptographic software (Ed25519 signature verification, AES-256-GCM
local secret storage, and TLS/HTTPS networking). Distribution and use must comply with applicable
export-control and import regulations in `[Jurisdiction]` and the user's country.

## 5. Warranty Disclaimer & Limitation of Liability

To the maximum extent permitted by applicable law in `[Jurisdiction]`, `[Product Name]` is
provided "AS IS" without warranties of merchantability, fitness for a particular purpose, or
uninterrupted operation. `[Insert jurisdiction-specific liability cap and indemnification terms
reviewed by legal counsel.]`

## 6. Governing Law & Contact

This Agreement is governed by the laws of `[Jurisdiction]`. Questions may be directed to
`[Contact Email]`.
