use super::*;

fn settings_with(switch: Switch) -> Settings {
    let mut settings = Settings::default();
    settings.switches.insert(switch);
    settings
}

#[test]
fn link_rules_preserve_query_spelling_fragment_and_hostname_bounds() {
    let rules = LinkRules {
        keep: "utm_*".into(),
        extra: "trace".into(),
        sites: "example.com=ref,m; invalid".into(),
    };
    assert_eq!(
        rules.clean("https://a.example.com/a?utm_x=1&sig=a%2Bb&%52Ef=2&trace=3&m&sig=two#Frag"),
        Some("https://a.example.com/a?utm_x=1&sig=a%2Bb&sig=two#Frag".into())
    );
    assert_eq!(rules.clean("https://badexample.com/?ref=2"), None);
    assert_eq!(
        rules.clean("https://example.com/?trace=1#fragment"),
        Some("https://example.com/#fragment".into())
    );
    assert_eq!(
        rules.clean("https://example.com/?trace=1 other content"),
        None
    );
    assert_eq!(
        clean_web_link("https://youtu.be/clip?t=14&si=1"),
        Some("https://youtu.be/clip?t=14".into())
    );
    assert_eq!(
        clean_web_link("https://mobile.twitter.com/example?s=2&t=3"),
        Some("https://mobile.twitter.com/example".into())
    );
    assert_eq!(
        clean_web_link("https://example.com/?id=1&fbclid=2"),
        Some("https://example.com/?id=1".into())
    );
}

#[test]
fn cleanup_writes_one_lone_native_url_and_skips_mixed_items() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    history.set_settings(settings_with(Switch::CleanCopiedLinks), 0)?;
    let mut board = FakeBoard::default();
    let env = CaptureEnvironment::default();
    history.capture().start(&board);
    board.copy(&[
        (Format::Url, "https://example.com/?utm_test=1"),
        (Format::UrlTitle, "Example"),
        (Format::OtherUndeclared, "metadata"),
    ]);
    history.poll(&mut board, &env, 1)?;
    history.poll(&mut board, &env, 2)?;
    assert_eq!(history.list()?.entries.len(), 1);
    assert_eq!(
        board.writes,
        [(
            BoardWrite::Link {
                url: "https://example.com/".into(),
                url_flavor: true,
                title: Some("Example".into())
            },
            WriteOrigin::Internal
        )]
    );
    board.copy(&[
        (Format::Url, "https://example.com/?utm_test=2"),
        (Format::Rtf, "unrelated"),
    ]);
    history.poll(&mut board, &env, 3)?;
    assert_eq!(board.writes.len(), 1);
    Ok(())
}

struct PlainHost {
    board: FakeBoard,
    trusted: bool,
    held: bool,
    native: NativePaste,
    posts: usize,
    prepared: usize,
}

impl Default for PlainHost {
    fn default() -> Self {
        Self {
            board: FakeBoard::default(),
            trusted: true,
            held: false,
            native: NativePaste::Unavailable,
            posts: 0,
            prepared: 0,
        }
    }
}

impl PlainPasteHost for PlainHost {
    type Clipboard = FakeBoard;

    fn board(&mut self) -> &mut FakeBoard {
        &mut self.board
    }
    fn accessibility(&mut self) -> bool {
        self.trusted
    }
    fn prepare_write(&mut self) {
        self.prepared += 1;
    }
    fn did_write(&mut self, _version: i64) {}
    fn native_paste(&mut self) -> NativePaste {
        self.native
    }
    fn modifiers_held(&self) -> bool {
        self.held
    }
    fn post_paste(&mut self) {
        self.posts += 1;
    }
}

#[test]
fn plain_paste_falls_back_to_native_for_file_promises_and_media_names() {
    let settings = settings_with(Switch::PastePlainText);
    for extra in [
        Format::FilePromise,
        Format::FileUrl,
        Format::Png,
        Format::Media,
        Format::Pdf,
    ] {
        let mut host = PlainHost::default();
        host.board.copy(&[
            (Format::PlainText, "https://example.com/image.png"),
            (extra, "payload"),
        ]);
        let mut paste = PlainPaste::default();
        assert_eq!(paste.run(&settings, &mut host, 0), PlainPasteEffect::At(80));
        assert_eq!(
            paste.advance(&settings, &mut host, 80),
            PlainPasteEffect::At(140)
        );
        assert_eq!(
            paste.advance(&settings, &mut host, 140),
            PlainPasteEffect::Complete(PlainPasteResult::Posted)
        );
        assert_eq!(host.posts, 1);
        assert!(host.board.writes.is_empty());
    }
}

#[test]
fn a_native_match_style_timeout_never_causes_a_second_paste() {
    let mut host = PlainHost {
        native: NativePaste::TimedOut,
        ..PlainHost::default()
    };
    host.board.copy(&[(Format::PlainText, "formatted text")]);
    let settings = settings_with(Switch::PastePlainText);
    let mut paste = PlainPaste::default();
    paste.run(&settings, &mut host, 0);
    assert_eq!(
        paste.advance(&settings, &mut host, 80),
        PlainPasteEffect::Complete(PlainPasteResult::Native)
    );
    assert_eq!(host.posts, 0);
    assert!(host.board.writes.is_empty());
}

#[test]
fn plain_paste_waits_for_release_and_a_second_press_waits_for_the_receiver() {
    let settings = settings_with(Switch::PastePlainText);
    let mut host = PlainHost {
        held: true,
        ..PlainHost::default()
    };
    host.board
        .copy(&[(Format::PlainText, "  plain  "), (Format::Rtf, "format")]);
    let mut paste = PlainPaste::default();
    paste.run(&settings, &mut host, 0);
    assert_eq!(
        paste.advance(&settings, &mut host, 80),
        PlainPasteEffect::At(95)
    );
    assert_eq!(
        paste.advance(&settings, &mut host, 95),
        PlainPasteEffect::At(110)
    );
    host.held = false;
    assert_eq!(
        paste.advance(&settings, &mut host, 110),
        PlainPasteEffect::At(170)
    );
    assert_eq!(
        paste.advance(&settings, &mut host, 170),
        PlainPasteEffect::At(670)
    );
    assert_eq!(host.posts, 1);
    assert_eq!(
        paste.run(&settings, &mut host, 200),
        PlainPasteEffect::At(670)
    );
    assert_eq!(host.board.writes.len(), 1);
    assert_eq!(
        paste.advance(&settings, &mut host, 670),
        PlainPasteEffect::At(750)
    );
    assert_eq!(host.prepared, 1);
    assert_eq!(
        host.board.writes[0],
        (BoardWrite::Text("  plain  ".into()), WriteOrigin::Internal)
    );
    let BoardWrite::Restore(snapshot) = &host.board.writes[1].0 else {
        panic!("expected full restore")
    };
    assert_eq!(snapshot[0][1].1, b"format");
}

#[test]
fn switching_plain_paste_off_mid_way_gives_the_board_back_and_pastes_nothing() {
    let mut settings = settings_with(Switch::PastePlainText);
    let mut host = PlainHost::default();
    host.board
        .copy(&[(Format::PlainText, "plain"), (Format::Rtf, "format")]);
    let mut paste = PlainPaste::default();
    paste.run(&settings, &mut host, 0);
    paste.advance(&settings, &mut host, 80);
    assert_eq!(host.board.writes.len(), 1, "the board is lent");
    settings.switches.remove(&Switch::PastePlainText);
    assert_eq!(
        paste.advance(&settings, &mut host, 1_000),
        PlainPasteEffect::Idle
    );
    assert!(matches!(
        host.board.writes.last(),
        Some((BoardWrite::Restore(_), _))
    ));
    assert_eq!(host.posts, 0);
}

#[test]
fn newer_user_writes_win_over_lent_paste_and_restore() {
    let settings = settings_with(Switch::PastePlainText);
    let mut host = PlainHost::default();
    host.board.copy(&[(Format::PlainText, "first")]);
    let mut paste = PlainPaste::default();
    paste.run(&settings, &mut host, 0);
    host.board.copy(&[(Format::PlainText, "user before lend")]);
    assert_eq!(
        paste.advance(&settings, &mut host, 80),
        PlainPasteEffect::Complete(PlainPasteResult::Superseded)
    );
    assert!(host.board.writes.is_empty());
    paste.run(&settings, &mut host, 100);
    paste.advance(&settings, &mut host, 180);
    host.board.copy(&[(Format::PlainText, "user after lend")]);
    assert_eq!(
        paste.advance(&settings, &mut host, 240),
        PlainPasteEffect::Complete(PlainPasteResult::Superseded)
    );
    assert_eq!(host.posts, 0);
    assert_eq!(host.board.writes.len(), 1);
}

#[test]
fn incomplete_snapshot_write_failure_and_sleep_gap_do_not_deliver() {
    let settings = settings_with(Switch::PastePlainText);
    let mut host = PlainHost::default();
    let mut paste = PlainPaste::default();
    host.board.fixture(vec![vec![
        (Format::PlainText, Some(b"text".to_vec())),
        (Format::OtherUndeclared, None),
    ]]);
    paste.run(&settings, &mut host, 0);
    assert_eq!(
        paste.advance(&settings, &mut host, 80),
        PlainPasteEffect::Complete(PlainPasteResult::Refused(PlainPasteError::Clipboard))
    );
    assert!(host.board.writes.is_empty());
    host.board.copy(&[(Format::PlainText, "can snapshot this")]);
    host.board.fail_write = Some(BoardError::WriteChanged(host.board.version() + 1));
    paste.run(&settings, &mut host, 100);
    assert_eq!(
        paste.advance(&settings, &mut host, 180),
        PlainPasteEffect::Complete(PlainPasteResult::Refused(PlainPasteError::Clipboard))
    );
    assert!(matches!(
        host.board.writes.last(),
        Some((BoardWrite::Restore(_), _))
    ));
    paste.run(&settings, &mut host, 200);
    assert_eq!(
        paste.advance(&settings, &mut host, 1_300),
        PlainPasteEffect::Complete(PlainPasteResult::Superseded)
    );
    assert_eq!(host.posts, 0);
    host.trusted = false;
    assert_eq!(
        paste.run(&settings, &mut host, 1_301),
        PlainPasteEffect::Complete(PlainPasteResult::Refused(PlainPasteError::Accessibility))
    );
}

fn key(key: FinderKey, code: u16) -> FinderKeyEvent {
    FinderKeyEvent {
        key,
        code,
        repeat: false,
        generated: false,
    }
}

fn request(route: FinderRoute) -> FinderRequest {
    let FinderRoute::Check(request) = route else {
        panic!("expected focus check");
    };
    request
}

#[test]
fn finder_cut_is_a_pending_version_and_moves_once() {
    let mut keys = FinderKeys::default();
    let cut = key(FinderKey::CommandX, 7);
    let paste = key(FinderKey::CommandV, 9);
    assert_eq!(keys.down(paste, Some(11)), FinderRoute::Pass);
    let cut_request = request(keys.down(cut, Some(11)));
    assert_eq!(
        keys.resolve(cut_request, Some(FinderFocus::FileSelection), 30),
        FinderRoute::Copy
    );
    assert_eq!(
        keys.down(
            FinderKeyEvent {
                repeat: true,
                ..cut
            },
            Some(11)
        ),
        FinderRoute::Swallow
    );
    assert_eq!(keys.up(cut.code), FinderRoute::Swallow);
    let paste_request = request(keys.down(paste, Some(11)));
    assert_eq!(
        keys.resolve(paste_request, Some(FinderFocus::Text), 31),
        FinderRoute::Replay
    );
    keys.up(paste.code);
    let paste_request = request(keys.down(paste, Some(11)));
    assert_eq!(
        keys.resolve(paste_request, Some(FinderFocus::FileList), 31),
        FinderRoute::Move
    );
    keys.up(paste.code);
    assert_eq!(keys.down(paste, Some(11)), FinderRoute::Pass);
}

#[test]
fn finder_cut_drops_stale_work_and_rename_only_targets_finder() {
    let mut keys = FinderKeys::default();
    let cut = key(FinderKey::CommandX, 7);
    let paste = key(FinderKey::CommandV, 9);
    let cut_request = request(keys.down(cut, Some(11)));
    keys.up(cut.code);
    assert_eq!(
        keys.resolve(cut_request, Some(FinderFocus::FileList), 30),
        FinderRoute::Replay
    );
    let cut_request = request(keys.down(cut, Some(11)));
    assert_eq!(
        keys.resolve(cut_request, Some(FinderFocus::FileSelection), 30),
        FinderRoute::Copy
    );
    let paste_request = request(keys.down(paste, Some(11)));
    assert_eq!(
        keys.resolve(paste_request, Some(FinderFocus::FileList), 32),
        FinderRoute::Replay
    );
    let rename = request(keys.rename(RenameFront::Finder(11)));
    assert_eq!(keys.resolve(rename, None, 32), FinderRoute::Drop);
    assert_eq!(keys.rename(RenameFront::Launcher), FinderRoute::Drop);
    let rename = request(keys.activated(RenameFront::Finder(11)));
    assert_eq!(
        keys.resolve(rename, Some(FinderFocus::FileList), 32),
        FinderRoute::Rename
    );
}

#[derive(Default)]
struct PathReader {
    finder_selection: Vec<String>,
    finder_folder: Option<String>,
    browser: Option<String>,
    page: Option<String>,
    focused: Option<String>,
    main: Option<String>,
    selected_tabs: usize,
    clipboard: Option<String>,
    failure: Option<CopyPathError>,
}

impl CopyPathReader for PathReader {
    fn finder_selection(&mut self) -> Result<Vec<String>, CopyPathError> {
        self.failure
            .map_or_else(|| Ok(self.finder_selection.clone()), Err)
    }
    fn finder_folder(&mut self) -> Result<Option<String>, CopyPathError> {
        Ok(self.finder_folder.clone())
    }
    fn browser_address(
        &mut self,
        _bundle: &str,
        _kind: Browser,
    ) -> Result<Option<String>, CopyPathError> {
        self.failure.map_or_else(|| Ok(self.browser.clone()), Err)
    }
    fn web_area(&mut self, _pid: i32) -> Result<Option<String>, CopyPathError> {
        Ok(self.page.clone())
    }
    fn document(&mut self, _pid: i32, window: Window) -> Result<Option<String>, CopyPathError> {
        Ok(match window {
            Window::Focused => self.focused.clone(),
            Window::Main => self.main.clone(),
        })
    }
    fn selected_tabs(&mut self, _pid: i32) -> Result<usize, CopyPathError> {
        self.failure.map_or(Ok(self.selected_tabs), Err)
    }
    fn browser_copy(&mut self, _pid: i32) -> Result<Option<String>, CopyPathError> {
        Ok(self.clipboard.clone())
    }
}

fn target(bundle: &str) -> CopyPathTarget {
    CopyPathTarget {
        pid: 13,
        bundle_id: Some(bundle.into()),
    }
}

#[test]
fn copy_path_uses_finder_order_and_never_resolves_remote_file_urls() -> Result<(), CopyPathError> {
    let mut reader = PathReader {
        finder_selection: [
            "/home/user/",
            "file://localhost/home/user/a%20b",
            "file://remote.invalid/document",
            "/",
        ]
        .map(str::to_owned)
        .into(),
        ..PathReader::default()
    };
    let finder = target("com.apple.finder");
    assert_eq!(
        CopyPath::resolve(&finder, "/home/user", &mut reader)?.text,
        "~\n~/a b\n/"
    );
    reader.finder_selection.clear();
    reader.finder_folder = Some("/home/user/Downloads/".into());
    assert_eq!(
        CopyPath::resolve(&finder, "/home/user", &mut reader)?.text,
        "~/Downloads"
    );
    reader.failure = Some(CopyPathError::FinderAutomation);
    assert_eq!(
        CopyPath::resolve(&finder, "/home/user", &mut reader),
        Err(CopyPathError::FinderAutomation)
    );
    Ok(())
}

#[test]
fn copy_path_checks_selected_tabs_and_ends_on_a_nonempty_invalid_document()
-> Result<(), CopyPathError> {
    let firefox = target("org.mozilla.firefox");
    let mut reader = PathReader {
        page: Some("https://example.com/a?utm_campaign=x".into()),
        selected_tabs: 2,
        clipboard: Some("https://example.com/b?fbclid=b\nhttps://example.com/a".into()),
        ..PathReader::default()
    };
    assert_eq!(
        CopyPath::resolve(&firefox, "/home/user", &mut reader)?,
        CopyPathResult {
            text: "https://example.com/b\nhttps://example.com/a".into(),
            links: Some(2),
        }
    );
    reader.clipboard = Some("https://example.com/outside".into());
    assert_eq!(
        CopyPath::resolve(&firefox, "/home/user", &mut reader)?.text,
        "https://example.com/a"
    );
    reader.failure = Some(CopyPathError::Accessibility);
    assert_eq!(
        CopyPath::resolve(&firefox, "/home/user", &mut reader),
        Err(CopyPathError::Accessibility)
    );
    reader.failure = None;
    reader.focused = Some("unsupported content".into());
    reader.main = Some("https://example.com/never".into());
    assert_eq!(
        CopyPath::resolve(&target("example.app"), "/home/user", &mut reader),
        Err(CopyPathError::Unavailable)
    );
    Ok(())
}

#[test]
fn replacing_a_copy_path_request_drops_its_stale_result() -> Result<(), CopyPathError> {
    let mut requests = CopyPath::default();
    let settings = settings_with(Switch::CopyPath);
    let old = requests.begin(&settings)?;
    let newest = requests.begin(&settings)?;
    let mut board = FakeBoard::default();
    let result = CopyPathResult {
        text: "/example/path.txt".into(),
        links: None,
    };
    assert!(requests.finish(old, result.clone(), &mut board)?.is_none());
    assert_eq!(
        requests.finish(newest, result.clone(), &mut board)?,
        Some(result)
    );
    assert_eq!(board.writes[0].1, WriteOrigin::Ordinary);
    let rejected = requests.begin(&settings)?;
    board.fail_write = Some(BoardError::Write);
    let result = CopyPathResult {
        text: "/example/path.txt".into(),
        links: None,
    };
    assert_eq!(
        requests.finish(rejected, result, &mut board),
        Err(CopyPathError::Write)
    );
    Ok(())
}

#[test]
fn finder_image_gate_ignores_files_and_swallow_duplicates_only_for_the_intercepted_key() {
    let mut saves = ImageSaves::default();
    let paste = key(FinderKey::CommandV, 9);
    let mut board = FakeBoard::default();
    board.copy(&[(Format::Png, "pixels"), (Format::FileUrl, "/file")]);
    assert_eq!(
        saves.down(paste, Some(10), || Frame::read(&board, board.version())
            .ok()),
        ImageKeyRoute::Pass
    );
    board.copy(&[(Format::Tiff, "tiff"), (Format::Png, "png")]);
    let ImageKeyRoute::Save(token) = saves.down(paste, Some(10), || {
        Frame::read(&board, board.version()).ok()
    }) else {
        panic!("expected save")
    };
    assert_eq!(token.flavor.format, Format::Png);
    assert_eq!(
        saves.down(
            FinderKeyEvent {
                repeat: true,
                ..paste
            },
            Some(10),
            || None
        ),
        ImageKeyRoute::Swallow
    );
    assert_eq!(saves.up(paste.code), ImageKeyRoute::Swallow);
    assert_eq!(
        saves.down(paste, Some(10), || panic!(
            "busy gate does not read clipboard"
        )),
        ImageKeyRoute::Pass
    );
    saves.cancel();
    assert!(!saves.accepts(&token));
}

#[test]
fn finder_image_names_collide_without_overwriting_and_respect_cancellation() -> std::io::Result<()>
{
    let folder = tempfile::tempdir()?;
    let stamp = "20261015_140508";
    let png = b"\x89PNG\r\n\x1a\nfixture";
    assert_eq!(
        save_png(std::path::Path::new("relative"), stamp, png, || true),
        Err(ImageSaveError::NoFolder)
    );
    let large = vec![0; MAX_FINDER_IMAGE_BYTES + 1];
    assert_eq!(
        save_png(folder.path(), stamp, &large, || true),
        Err(ImageSaveError::TooLarge)
    );
    assert_eq!(
        save_png(folder.path(), stamp, png, || false),
        Err(ImageSaveError::Cancelled)
    );
    for n in 1..=10 {
        let saved = save_png(folder.path(), stamp, png, || true).expect("next available filename");
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        assert_eq!(
            saved.file_name().expect("file name"),
            format!("Pasted_Image_{stamp}{suffix}.png").as_str()
        );
    }
    assert_eq!(
        save_png(folder.path(), stamp, png, || true),
        Err(ImageSaveError::Save)
    );
    assert_eq!(
        save_png(folder.path(), stamp, b"unreadable", || true),
        Err(ImageSaveError::Unreadable)
    );
    assert_eq!(
        fs::read(folder.path().join(format!("Pasted_Image_{stamp}.png")))?,
        png
    );
    Ok(())
}
