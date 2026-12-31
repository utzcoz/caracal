use caracal_proto::{
    INPUT_KEY_MOD_ALT, INPUT_KEY_MOD_CTRL, INPUT_KEY_MOD_LOCK, INPUT_KEY_MOD_NUM,
    INPUT_KEY_MOD_SHIFT, INPUT_KEY_MOD_SUPER,
};
use std::ffi::CString;
use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};
use std::process::{Command, Stdio};

// Linux evdev key codes for modifier tracking.
const KEY_LEFTSHIFT: u32 = 42;
const KEY_RIGHTSHIFT: u32 = 54;
const KEY_CAPSLOCK: u32 = 58;
const KEY_LEFTCTRL: u32 = 29;
const KEY_RIGHTCTRL: u32 = 97;
const KEY_LEFTALT: u32 = 56;
const KEY_RIGHTALT: u32 = 100;
const KEY_NUMLOCK: u32 = 69;
const KEY_LEFTMETA: u32 = 125;
const KEY_RIGHTMETA: u32 = 126;

pub const US_QWERTY_XKB_KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "evdev_us" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9;
    <AE01> = 10;
    <AE02> = 11;
    <AE03> = 12;
    <AE04> = 13;
    <AE05> = 14;
    <AE06> = 15;
    <AE07> = 16;
    <AE08> = 17;
    <AE09> = 18;
    <AE10> = 19;
    <AE11> = 20;
    <AE12> = 21;
    <BKSP> = 22;
    <TAB> = 23;
    <AD01> = 24;
    <AD02> = 25;
    <AD03> = 26;
    <AD04> = 27;
    <AD05> = 28;
    <AD06> = 29;
    <AD07> = 30;
    <AD08> = 31;
    <AD09> = 32;
    <AD10> = 33;
    <AD11> = 34;
    <AD12> = 35;
    <RTRN> = 36;
    <LCTL> = 37;
    <AC01> = 38;
    <AC02> = 39;
    <AC03> = 40;
    <AC04> = 41;
    <AC05> = 42;
    <AC06> = 43;
    <AC07> = 44;
    <AC08> = 45;
    <AC09> = 46;
    <AC10> = 47;
    <AC11> = 48;
    <TLDE> = 49;
    <LFSH> = 50;
    <BKSL> = 51;
    <AB01> = 52;
    <AB02> = 53;
    <AB03> = 54;
    <AB04> = 55;
    <AB05> = 56;
    <AB06> = 57;
    <AB07> = 58;
    <AB08> = 59;
    <AB09> = 60;
    <AB10> = 61;
    <RTSH> = 62;
    <KPMU> = 63;
    <LALT> = 64;
    <SPCE> = 65;
    <CAPS> = 66;
    <FK01> = 67;
    <FK02> = 68;
    <FK03> = 69;
    <FK04> = 70;
    <FK05> = 71;
    <FK06> = 72;
    <FK07> = 73;
    <FK08> = 74;
    <FK09> = 75;
    <FK10> = 76;
    <NMLK> = 77;
    <SCLK> = 78;
    <KP7> = 79;
    <KP8> = 80;
    <KP9> = 81;
    <KPSU> = 82;
    <KP4> = 83;
    <KP5> = 84;
    <KP6> = 85;
    <KPAD> = 86;
    <KP1> = 87;
    <KP2> = 88;
    <KP3> = 89;
    <KP0> = 90;
    <KPDL> = 91;
    <FK11> = 95;
    <FK12> = 96;
    <KPEN> = 104;
    <RCTL> = 105;
    <KPDV> = 106;
    <PRSC> = 107;
    <RALT> = 108;
    <HOME> = 110;
    <UP> = 111;
    <PGUP> = 112;
    <LEFT> = 113;
    <RGHT> = 114;
    <END> = 115;
    <DOWN> = 116;
    <PGDN> = 117;
    <INS> = 118;
    <DELE> = 119;
    <KPEQ> = 125;
    <PAUS> = 127;
    <KPPT> = 129;
    <LWIN> = 133;
    <RWIN> = 134;
    <MENU> = 147;

    indicator 1 = "Caps Lock";
    indicator 2 = "Num Lock";
    indicator 3 = "Scroll Lock";
};

xkb_types "complete" {
    virtual_modifiers NumLock, Alt, LevelThree, Super;

    type "ONE_LEVEL" {
        modifiers = none;
        level_name[Level1] = "Any";
    };
    type "TWO_LEVEL" {
        modifiers = Shift;
        map[Shift] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
    };
    type "ALPHABETIC" {
        modifiers = Shift + Lock;
        map[Shift] = Level2;
        map[Lock] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Caps";
    };
    type "KEYPAD" {
        modifiers = Shift + NumLock;
        map[Shift] = Level2;
        map[NumLock] = Level2;
        level_name[Level1] = "Number";
        level_name[Level2] = "Base";
    };
};

xkb_compatibility "complete" {
    virtual_modifiers NumLock, Alt, LevelThree, Super;

    interpret Shift_L+AnyOf(all) { action = SetMods(modifiers=Shift, clearLocks); };
    interpret Shift_R+AnyOf(all) { action = SetMods(modifiers=Shift, clearLocks); };
    interpret Control_L+AnyOf(all) { action = SetMods(modifiers=Control, clearLocks); };
    interpret Control_R+AnyOf(all) { action = SetMods(modifiers=Control, clearLocks); };
    interpret Alt_L+AnyOf(all) { action = SetMods(modifiers=Mod1, clearLocks); };
    interpret Alt_R+AnyOf(all) { action = SetMods(modifiers=Mod1, clearLocks); };
    interpret Super_L+AnyOf(all) { action = SetMods(modifiers=Mod4, clearLocks); };
    interpret Super_R+AnyOf(all) { action = SetMods(modifiers=Mod4, clearLocks); };
    interpret Caps_Lock+AnyOf(all) { action = LockMods(modifiers=Lock); };
    interpret Num_Lock+AnyOf(all) { action = LockMods(modifiers=Mod2); };
    interpret Any+AnyOf(all) { action = NoAction(); };

    indicator "Caps Lock" {
        whichModState = locked;
        modifiers = Lock;
    };
    indicator "Num Lock" {
        whichModState = locked;
        modifiers = NumLock;
    };
    indicator "Scroll Lock" {
        whichModState = locked;
        modifiers = Mod3;
    };
};

xkb_symbols "us" {
    name[Group1] = "English (US)";

    key <ESC>  { [ Escape ] };
    key <AE01> { [ 1, exclam ] };
    key <AE02> { [ 2, at ] };
    key <AE03> { [ 3, numbersign ] };
    key <AE04> { [ 4, dollar ] };
    key <AE05> { [ 5, percent ] };
    key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] };
    key <AE08> { [ 8, asterisk ] };
    key <AE09> { [ 9, parenleft ] };
    key <AE10> { [ 0, parenright ] };
    key <AE11> { [ minus, underscore ] };
    key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace, BackSpace ] };
    key <TAB>  { [ Tab, ISO_Left_Tab ] };

    key <AD01> { [ q, Q ] };
    key <AD02> { [ w, W ] };
    key <AD03> { [ e, E ] };
    key <AD04> { [ r, R ] };
    key <AD05> { [ t, T ] };
    key <AD06> { [ y, Y ] };
    key <AD07> { [ u, U ] };
    key <AD08> { [ i, I ] };
    key <AD09> { [ o, O ] };
    key <AD10> { [ p, P ] };
    key <AD11> { [ bracketleft, braceleft ] };
    key <AD12> { [ bracketright, braceright ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };

    key <AC01> { [ a, A ] };
    key <AC02> { [ s, S ] };
    key <AC03> { [ d, D ] };
    key <AC04> { [ f, F ] };
    key <AC05> { [ g, G ] };
    key <AC06> { [ h, H ] };
    key <AC07> { [ j, J ] };
    key <AC08> { [ k, K ] };
    key <AC09> { [ l, L ] };
    key <AC10> { [ semicolon, colon ] };
    key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] };
    key <LFSH> { [ Shift_L ] };
    key <BKSL> { [ backslash, bar ] };

    key <AB01> { [ z, Z ] };
    key <AB02> { [ x, X ] };
    key <AB03> { [ c, C ] };
    key <AB04> { [ v, V ] };
    key <AB05> { [ b, B ] };
    key <AB06> { [ n, N ] };
    key <AB07> { [ m, M ] };
    key <AB08> { [ comma, less ] };
    key <AB09> { [ period, greater ] };
    key <AB10> { [ slash, question ] };
    key <RTSH> { [ Shift_R ] };
    key <KPMU> { [ KP_Multiply ] };
    key <LALT> { [ Alt_L ] };
    key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };

    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] };
    key <FK08> { [ F8 ] };
    key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] };
    key <NMLK> { [ Num_Lock ] };
    key <SCLK> { [ Scroll_Lock ] };

    key <KP7>  { type="KEYPAD", [ KP_Home, KP_7 ] };
    key <KP8>  { type="KEYPAD", [ KP_Up, KP_8 ] };
    key <KP9>  { type="KEYPAD", [ KP_Prior, KP_9 ] };
    key <KPSU> { [ KP_Subtract ] };
    key <KP4>  { type="KEYPAD", [ KP_Left, KP_4 ] };
    key <KP5>  { type="KEYPAD", [ KP_Begin, KP_5 ] };
    key <KP6>  { type="KEYPAD", [ KP_Right, KP_6 ] };
    key <KPAD> { [ KP_Add ] };
    key <KP1>  { type="KEYPAD", [ KP_End, KP_1 ] };
    key <KP2>  { type="KEYPAD", [ KP_Down, KP_2 ] };
    key <KP3>  { type="KEYPAD", [ KP_Next, KP_3 ] };
    key <KP0>  { type="KEYPAD", [ KP_Insert, KP_0 ] };
    key <KPDL> { type="KEYPAD", [ KP_Delete, KP_Decimal ] };

    key <FK11> { [ F11 ] };
    key <FK12> { [ F12 ] };
    key <KPEN> { [ KP_Enter ] };
    key <RCTL> { [ Control_R ] };
    key <KPDV> { [ KP_Divide ] };
    key <PRSC> { [ Print, Sys_Req ] };
    key <RALT> { [ Alt_R ] };
    key <HOME> { [ Home ] };
    key <UP>   { [ Up ] };
    key <PGUP> { [ Prior ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <END>  { [ End ] };
    key <DOWN> { [ Down ] };
    key <PGDN> { [ Next ] };
    key <INS>  { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <KPEQ> { [ KP_Equal ] };
    key <PAUS> { [ Pause, Break ] };
    key <KPPT> { [ KP_Separator ] };
    key <LWIN> { [ Super_L ] };
    key <RWIN> { [ Super_R ] };
    key <MENU> { [ Menu ] };

    modifier_map Shift   { <LFSH>, <RTSH> };
    modifier_map Lock    { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1    { <LALT>, <RALT> };
    modifier_map Mod2    { <NMLK> };
    modifier_map Mod4    { <LWIN>, <RWIN> };
};
};
"#;

const DEPRESSED_MOD_MASK: u32 =
    INPUT_KEY_MOD_SHIFT | INPUT_KEY_MOD_CTRL | INPUT_KEY_MOD_ALT | INPUT_KEY_MOD_SUPER;
const LOCKED_MOD_MASK: u32 = INPUT_KEY_MOD_LOCK | INPUT_KEY_MOD_NUM;

pub fn parse_xkb_layout_spec(
    layout: Option<&str>,
    variant: Option<&str>,
) -> Option<(String, Option<String>)> {
    let raw_layout = layout?.trim().to_ascii_lowercase();
    let valid_layout =
        (2..=8).contains(&raw_layout.len()) && raw_layout.bytes().all(|b| b.is_ascii_lowercase());
    if !valid_layout {
        return None;
    }
    let clean_variant = match variant.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(v) => {
            let lv = v.to_ascii_lowercase();
            let valid_var = (1..=16).contains(&lv.len())
                && lv.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                });
            if !valid_var {
                return None;
            }
            Some(lv)
        }
    };
    if raw_layout == "us" && clean_variant.is_none() {
        return None;
    }
    Some((raw_layout, clean_variant))
}

fn compile_custom_xkb_keymap(layout: &str, variant: Option<&str>) -> Option<String> {
    let mut setxkb = Command::new("setxkbmap");
    setxkb.arg("-layout").arg(layout);
    if let Some(v) = variant {
        setxkb.arg("-variant").arg(v);
    }
    let desc = setxkb
        .arg("-print")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !desc.status.success() || desc.stdout.is_empty() {
        return None;
    }
    let mut xkb = Command::new("xkbcomp")
        .args(["-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = xkb.stdin.take() {
        stdin.write_all(&desc.stdout).ok()?;
    }
    let compiled = xkb.wait_with_output().ok()?;
    if !compiled.status.success() {
        return None;
    }
    let text = String::from_utf8(compiled.stdout).ok()?;
    text.contains("xkb_keymap").then_some(text)
}

pub fn create_keymap_memfd(fallback_dir: &str) -> Option<(OwnedFd, u32)> {
    let env_layout = std::env::var("CARACAL_XKB_LAYOUT").ok();
    let env_variant = std::env::var("CARACAL_XKB_VARIANT").ok();
    let custom = parse_xkb_layout_spec(env_layout.as_deref(), env_variant.as_deref())
        .and_then(|(l, v)| compile_custom_xkb_keymap(&l, v.as_deref()));
    let bytes = custom.as_deref().unwrap_or(US_QWERTY_XKB_KEYMAP).as_bytes();
    let total = bytes.len() + 1; // include trailing NUL required by Wayland xkb_v1
    let mut fd = unsafe { libc::memfd_create(c"caracal-keymap".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        let path = format!("{fallback_dir}/.caracal-keymap-{}", unsafe {
            libc::getpid()
        });
        let Ok(cpath) = CString::new(path) else {
            return None;
        };
        fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return None;
        }
        unsafe { libc::unlink(cpath.as_ptr()) };
    }

    let mut written = 0usize;
    while written < bytes.len() {
        let n = unsafe { libc::write(fd, bytes[written..].as_ptr().cast(), bytes.len() - written) };
        if n < 0 {
            let err = std::io::Error::last_os_error().raw_os_error();
            if err == Some(libc::EINTR) {
                continue;
            }
            unsafe { libc::close(fd) };
            return None;
        }
        written += n as usize;
    }

    let nul = 0u8;
    loop {
        let n = unsafe { libc::write(fd, (&nul as *const u8).cast(), 1) };
        if n == 1 {
            break;
        }
        if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        unsafe { libc::close(fd) };
        return None;
    }

    if unsafe { libc::lseek(fd, 0, libc::SEEK_SET) } != 0 {
        unsafe { libc::close(fd) };
        return None;
    }

    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    Some((owned, total as u32))
}

#[derive(Default)]
pub struct KeyboardModState {
    pub depressed: u32,
    pub locked: u32,
    pressed_keys: Vec<u32>,
}

impl KeyboardModState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_key(&mut self, evdev: u32, pressed: bool, host_mods: Option<u32>) -> bool {
        let prev_depressed = self.depressed;
        let prev_locked = self.locked;

        if pressed {
            if !self.pressed_keys.contains(&evdev) {
                self.pressed_keys.push(evdev);
            }
        } else {
            self.pressed_keys.retain(|&k| k != evdev);
        }

        if let Some(mods) = host_mods {
            self.depressed = mods & DEPRESSED_MOD_MASK;
            self.locked = mods & LOCKED_MOD_MASK;
        } else {
            self.recompute_depressed();
            if pressed {
                match evdev {
                    KEY_CAPSLOCK => self.locked ^= INPUT_KEY_MOD_LOCK,
                    KEY_NUMLOCK => self.locked ^= INPUT_KEY_MOD_NUM,
                    _ => {}
                }
            }
        }

        self.depressed != prev_depressed || self.locked != prev_locked
    }

    pub fn pressed_keys_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pressed_keys.len() * 4);
        for key in &self.pressed_keys {
            out.extend_from_slice(&key.to_ne_bytes());
        }
        out
    }

    #[allow(dead_code)]
    pub fn clear_pressed(&mut self) {
        self.pressed_keys.clear();
        self.depressed = 0;
    }

    fn recompute_depressed(&mut self) {
        let mut mask = 0u32;
        for &k in &self.pressed_keys {
            match k {
                KEY_LEFTSHIFT | KEY_RIGHTSHIFT => mask |= INPUT_KEY_MOD_SHIFT,
                KEY_LEFTCTRL | KEY_RIGHTCTRL => mask |= INPUT_KEY_MOD_CTRL,
                KEY_LEFTALT | KEY_RIGHTALT => mask |= INPUT_KEY_MOD_ALT,
                KEY_LEFTMETA | KEY_RIGHTMETA => mask |= INPUT_KEY_MOD_SUPER,
                _ => {}
            }
        }
        self.depressed = mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    #[test]
    fn keymap_memfd_has_trailing_nul_and_valid_sections() {
        let (fd, size) = create_keymap_memfd("/tmp").expect("memfd creation must succeed");
        assert_eq!(size as usize, US_QWERTY_XKB_KEYMAP.len() + 1);
        let mut buf = vec![0u8; size as usize];
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(n as usize, buf.len());
        assert_eq!(buf.last().copied(), Some(0));
        let text = std::str::from_utf8(&buf[..buf.len() - 1]).unwrap();
        assert!(text.contains("xkb_keymap"));
        assert!(text.contains("xkb_keycodes"));
        assert!(text.contains("xkb_types"));
        assert!(text.contains("xkb_compatibility"));
        assert!(text.contains("xkb_symbols"));
        assert!(text.contains("indicator 1 = \"Caps Lock\""));
        assert!(text.contains("indicator 2 = \"Num Lock\""));
        assert!(text.contains("indicator 3 = \"Scroll Lock\""));
    }

    #[test]
    fn modifier_state_tracks_evdev_and_host_sync() {
        let mut st = KeyboardModState::new();
        assert!(st.on_key(KEY_LEFTSHIFT, true, None));
        assert_eq!(st.depressed, INPUT_KEY_MOD_SHIFT);
        assert_eq!(
            st.pressed_keys_bytes(),
            KEY_LEFTSHIFT.to_ne_bytes().to_vec()
        );

        assert!(!st.on_key(30, true, None)); // KEY_A
        assert_eq!(st.pressed_keys_bytes().len(), 8);

        assert!(st.on_key(KEY_CAPSLOCK, true, None));
        assert_eq!(st.locked, INPUT_KEY_MOD_LOCK);

        assert!(st.on_key(KEY_LEFTSHIFT, false, None));
        assert_eq!(st.depressed, 0);

        assert!(st.on_key(
            KEY_LEFTCTRL,
            true,
            Some(INPUT_KEY_MOD_CTRL | INPUT_KEY_MOD_NUM)
        ));
        assert_eq!(st.depressed, INPUT_KEY_MOD_CTRL);
        assert_eq!(st.locked, INPUT_KEY_MOD_NUM);

        st.clear_pressed();
        assert_eq!(st.depressed, 0);
        assert_eq!(st.locked, INPUT_KEY_MOD_NUM);
        assert!(st.pressed_keys_bytes().is_empty());
    }

    #[test]
    fn parse_xkb_layout_spec_validates_and_skips_default_us() {
        assert_eq!(parse_xkb_layout_spec(None, None), None);
        assert_eq!(parse_xkb_layout_spec(Some("us"), None), None);
        assert_eq!(parse_xkb_layout_spec(Some("US"), Some("")), None);
        assert_eq!(
            parse_xkb_layout_spec(Some("de"), None),
            Some(("de".to_string(), None))
        );
        assert_eq!(
            parse_xkb_layout_spec(Some("us"), Some("dvorak")),
            Some(("us".to_string(), Some("dvorak".to_string())))
        );
        assert_eq!(
            parse_xkb_layout_spec(Some("fr"), Some("oss_nodeadkeys")),
            Some(("fr".to_string(), Some("oss_nodeadkeys".to_string())))
        );
        assert_eq!(parse_xkb_layout_spec(Some("de;rm -rf /"), None), None);
        assert_eq!(parse_xkb_layout_spec(Some("jp"), Some("bad variant")), None);
        assert_eq!(parse_xkb_layout_spec(Some("x"), None), None);
    }
}
