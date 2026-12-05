use super::*;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;

fn fake_path(names: &[&str]) -> (tempfile::TempDir, Tools) {
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        let file = dir.path().join(name);
        fs::write(&file, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let tools = Tools::with_path(Some(dir.path().as_os_str().to_owned()));
    (dir, tools)
}

fn argv(command: &Command) -> (String, Vec<String>) {
    let program = Path::new(command.get_program())
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let args = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    (program, args)
}

fn words(program: &str, args: &[&str]) -> (String, Vec<String>) {
    (
        program.to_owned(),
        args.iter().map(|a| (*a).to_owned()).collect(),
    )
}

#[test]
fn volume_goes_through_omarchy_when_it_is_installed() {
    let (_dir, tools) = fake_path(&["omarchy-audio-output-volume", "wpctl"]);
    let run = |step| argv(&tools.volume_command(step).unwrap());
    let omarchy = "omarchy-audio-output-volume";
    assert_eq!(run(Step::Raise), words(omarchy, &["raise"]));
    assert_eq!(run(Step::Lower), words(omarchy, &["lower"]));
    assert_eq!(run(Step::MuteToggle), words(omarchy, &["mute-toggle"]));
    assert_eq!(run(Step::By(7)), words(omarchy, &["+7"]));
    assert_eq!(run(Step::By(-12)), words(omarchy, &["-12"]));
    assert_eq!(
        tools.volume_command(Step::By(0)).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn volume_falls_back_to_wpctl() {
    let (_dir, tools) = fake_path(&["wpctl"]);
    let run = |step| argv(&tools.volume_command(step).unwrap());
    let sink = "@DEFAULT_AUDIO_SINK@";
    assert_eq!(
        run(Step::Raise),
        words("wpctl", &["set-volume", "-l", "1", sink, "5%+"])
    );
    assert_eq!(
        run(Step::Lower),
        words("wpctl", &["set-volume", "-l", "1", sink, "5%-"])
    );
    assert_eq!(
        run(Step::MuteToggle),
        words("wpctl", &["set-mute", sink, "toggle"])
    );
    assert_eq!(
        run(Step::By(-3)),
        words("wpctl", &["set-volume", "-l", "1", sink, "3%-"])
    );
    let (_none, bare) = fake_path(&[]);
    assert_eq!(
        bare.volume_command(Step::Raise).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn the_volume_read_prefers_pactl_and_parses_both_tools() {
    let (_dir, tools) = fake_path(&["pactl", "wpctl"]);
    let c_locale = |command: &Command| {
        command
            .get_envs()
            .any(|(key, value)| key == "LC_ALL" && value == Some("C".as_ref()))
    };
    assert!(c_locale(&tools.volume_read_command().unwrap()));
    assert_eq!(
        argv(&tools.volume_read_command().unwrap()),
        words("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])
    );
    let (_dir, tools) = fake_path(&["wpctl"]);
    assert!(c_locale(&tools.volume_read_command().unwrap()));
    assert_eq!(
        argv(&tools.volume_read_command().unwrap()),
        words("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
    );
    assert_eq!(
        parse_volume(
            "Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: 39321 /  60% / -13.31 dB\n        balance 0.20\n"
        ),
        Some(50)
    );
    assert_eq!(
        parse_volume("Volume: mono: 65536 / 100% / 0.00 dB\n"),
        Some(100)
    );
    assert_eq!(parse_volume("Volume: 0.45 [MUTED]\n"), Some(45));
    assert_eq!(parse_volume("Volume: 1.20\n"), Some(120));
    assert_eq!(parse_volume("No sink\n"), None);
    assert_eq!(volume_step(40, 55), Some(Step::By(15)));
    assert_eq!(volume_step(55, 40), Some(Step::By(-15)));
    assert_eq!(volume_step(40, 40), None);
}

#[test]
fn brightness_goes_through_omarchy_then_brightnessctl() {
    let (_dir, tools) = fake_path(&["omarchy-brightness-display", "brightnessctl"]);
    let run = |tools: &Tools, step| argv(&tools.brightness_command(step).unwrap());
    let omarchy = "omarchy-brightness-display";
    assert_eq!(run(&tools, Step::Raise), words(omarchy, &["+5%"]));
    assert_eq!(run(&tools, Step::By(-10)), words(omarchy, &["10%-"]));
    let (_dir, fallback) = fake_path(&["brightnessctl"]);
    assert_eq!(
        run(&fallback, Step::Lower),
        words("brightnessctl", &["set", "5%-"])
    );
    assert_eq!(
        run(&fallback, Step::By(20)),
        words("brightnessctl", &["set", "+20%"])
    );
    assert_eq!(
        fallback
            .brightness_command(Step::MuteToggle)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn polish_is_added_to_ocr_when_its_data_is_installed() {
    let (with, without) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(with.path().join("pol.traineddata"), "").unwrap();
    fs::write(without.path().join("eng.traineddata"), "").unwrap();
    assert_eq!(ocr_language(&[without.path().to_owned()]), "eng");
    assert_eq!(
        ocr_language(&[without.path().to_owned(), with.path().to_owned()]),
        "eng+pol"
    );
    assert!(
        tessdata_dirs(Some("/opt/td".as_ref()))
            .starts_with(&[PathBuf::from("/opt/td"), PathBuf::from("/opt/td/tessdata"),])
    );
    assert!(tessdata_dirs(None).contains(&PathBuf::from("/usr/share/tessdata")));
}

#[test]
fn universal_paste_uses_omarchy_and_falls_back_to_wtype() {
    let (_dir, tools) = fake_path(&["wtype"]);
    let keys = tools.universal_paste(None).unwrap().unwrap();
    assert_eq!(
        argv(&keys),
        words("wtype", &["-M", "ctrl", "v", "-m", "ctrl"])
    );

    let hypr = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(hypr.path().join(".socket.sock")).unwrap();
    let server = std::thread::spawn(move || {
        for answer in ["ok", "Invalid dispatcher"] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 64];
            let read = stream.read(&mut request).unwrap();
            assert_eq!(&request[..read], b"dispatch o.universal_paste");
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    let hyprland = Hyprland::new(hypr.path());
    assert!(tools.universal_paste(Some(&hyprland)).unwrap().is_none());
    assert!(tools.universal_paste(Some(&hyprland)).unwrap().is_some());
    server.join().unwrap();
}

#[test]
fn screenshots_and_text_go_through_omarchy_4_6_capture_scripts() {
    let (_dir, tools) = fake_path(&["omarchy-capture-screenshot", "omarchy-capture-text"]);
    let shot = |area, output| argv(&tools.omarchy_screenshot_command(area, output).unwrap());
    let script = "omarchy-capture-screenshot";
    assert_eq!(
        shot(ScreenshotArea::Region, ShotOutput::Save),
        words(script, &["region", "save"])
    );
    assert_eq!(
        shot(ScreenshotArea::Fullscreen, ShotOutput::Copy),
        words(script, &["fullscreen", "copy"])
    );
    assert_eq!(
        shot(ScreenshotArea::Smart, ShotOutput::Save),
        words(script, &["smart", "save"])
    );
    assert_eq!(
        shot(ScreenshotArea::Windows, ShotOutput::Copy),
        words(script, &["windows", "copy"])
    );
    let text = tools.omarchy_text_command("eng+pol").unwrap();
    assert_eq!(argv(&text), words("omarchy-capture-text", &[]));
    assert_eq!(
        text.get_envs().collect::<Vec<_>>(),
        [(OsStr::new("OMARCHY_OCR_LANGS"), Some(OsStr::new("eng+pol")))]
    );

    // Without Omarchy 4.6 the host captures with `screenshot_region` and `recognize_region`.
    let (_dir, bare) = fake_path(&["omarchy-cmd-screenshot", "grim", "slurp", "tesseract"]);
    assert!(
        bare.omarchy_screenshot_command(ScreenshotArea::Region, ShotOutput::Save)
            .is_none()
    );
    assert!(bare.omarchy_text_command("eng").is_none());
}
