# Privacy Policy Template (Counsel Review Required)

> **Draft Notice:** This template reflects Caracal's current technical data flows for legal
> counsel review. Replace bracketed placeholders (`[Company Name]`, `[Contact Email]`,
> `[Effective Date]`, `[Jurisdiction]`) before publishing commercially.

**Effective Date:** `[Effective Date]`  
**Data Controller / Publisher:** `[Company Name]` (`[Contact Email]`)

## 1. Local-First Processing

Caracal runs Debian Linux desktop applications directly on your Android device inside the app's
private sandbox. Files inside `/home/caracal`, installed Debian packages, clipboard data, and
application settings stay on your device unless you explicitly share or export them.

## 2. Credentials & Secrets

Secrets submitted by guest applications through the local secrets portal are encrypted using an
`AndroidKeyStore` AES-256-GCM key and stored locally in `filesDir/secrets.enc`. Caracal does not
transmit stored secrets to `[Company Name]` servers.

## 3. Permissions & Hardware Access

Caracal requests optional Android permissions only when you enable or invoke the corresponding
capability:

- **Camera (`CAMERA`) & Microphone (`RECORD_AUDIO`):** Used only while a guest app actively
  captures video or audio; sessions tear down on disconnect/EOF.
- **Notifications (`POST_NOTIFICATIONS`):** Used for foreground host status and guest portal
  notifications.
- **Screen Sharing (`MediaProjection`):** Triggered only after Android's system consent prompt.
- **USB & Storage Access Framework (SAF):** Granted per device or folder chosen by the user.
- **Optional All Files Access (`MANAGE_EXTERNAL_STORAGE`):** Disabled unless explicitly enabled
  by the user in Android Settings.

## 4. Network Requests

Caracal uses HTTPS-only transport rules (`network_security_config.xml`) for Android-initiated
requests, including:

- Downloading the Debian rootfs, optional Mesa GPU pack, signed catalog, or APK updates from
  configured official, regional mirror, or MDM-managed endpoints.
- Installing Linux packages requested by the user via APT or external `.deb` URLs (after user
  confirmation).

Third-party Debian mirrors, package repositories, and external websites are governed by their
respective privacy policies.

## 5. Diagnostics & Crash Reporting

Diagnostic bundles exported from **Diagnostics** include app configuration summaries and
redacted abnormal process exit records (`ApplicationExitInfo`). Bundles are generated locally
and shared only if you explicitly choose to send them. `[Describe any opt-in crash reporting
service, retention period, and opt-out mechanism added prior to launch.]`

## 6. Enterprise / MDM Configuration

When deployed on managed devices, an organization administrator may configure allowed mirrors,
catalog/update URLs, and bridge restrictions using Android `AppRestrictions`. Contact your
organization administrator for questions regarding managed device policies.

## 7. Contact & Data Rights

For privacy inquiries or requests applicable under `[Jurisdiction]` law, contact
`[Contact Email]`.
