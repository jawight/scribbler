use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

use scribbler::project::{Item, Kind};

use super::*;
use crate::{Workspace, project_windows::WindowState};

struct Fixture {
    ctx: egui::Context,
    workspace: Workspace,
    check: Check,
}

impl Fixture {
    fn new(source: Option<String>) -> Self {
        let mut workspace = Workspace::blank();
        workspace.window = Some(WindowState::default());
        workspace.project.items[0]
            .children
            .push(Item::new("Unsaved field notes", Kind::Text));
        workspace.edited();
        Self {
            ctx: egui::Context::default(),
            workspace,
            check: Check {
                source,
                active: None,
            },
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                self.workspace.help_menu(ui);
                let requested =
                    std::mem::take(&mut self.workspace.window.as_mut().unwrap().check_for_updates);
                self.check.show(requested, ui.ctx());
            },
        )
    }

    fn invoke(&mut self) {
        self.workspace.window.as_mut().unwrap().check_for_updates = true;
        self.frame(vec![]);
    }

    fn click(&mut self, caption: &str) -> egui::FullOutput {
        self.frame(vec![]);
        let pos =
            center(&self.frame(vec![]), caption).unwrap_or_else(|| panic!("Missing {caption}"));
        let mouse = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![mouse(true)]);
        self.frame(vec![mouse(false)])
    }

    fn shown(&mut self, caption: &str) {
        until(|| center(&self.frame(vec![]), caption).is_some());
        assert!(center(&self.frame(vec![]), "Cancel").is_none());
    }

    fn dismiss(&mut self) {
        self.click("OK");
        assert!(self.check.active.is_none());
    }

    fn pending(&mut self) {
        until(|| center(&self.frame(vec![]), "Cancel").is_some());
        assert!(matches!(self.check.active, Some((_, State::Pending(_)))));
    }
}

fn center(output: &egui::FullOutput, caption: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == caption => {
            Some(text.visual_bounding_rect().center())
        }
        _ => None,
    })
}

fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "condition timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

struct Server(TcpListener);

impl Server {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        Self(listener)
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.0.local_addr().unwrap())
    }

    fn accept(&self) -> TcpStream {
        let mut accepted = None;
        until(|| match self.0.accept() {
            Ok((stream, _)) => {
                accepted = Some(stream);
                true
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => false,
            Err(error) => panic!("could not accept fixture request: {error}"),
        });
        let stream = accepted.unwrap();
        // macOS can inherit the listener's nonblocking mode on accept.
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        assert!(header.starts_with("GET /releases "));
        loop {
            header.clear();
            assert_ne!(reader.read_line(&mut header).unwrap(), 0);
            if header == "\r\n" {
                break;
            }
        }
        stream
    }

    fn assert_no_request(&self) {
        assert_eq!(self.0.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }
}

fn reply(mut stream: TcpStream, body: &str) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn current(history: Option<&str>) -> String {
    serde_json::json!({
        "history_url": history,
        "releases": [{ "version": INSTALLED }]
    })
    .to_string()
}

const NEWER: &str = r#"{"releases":[{"version":"999.0.0","compatible":false},{"version":"9.10.0","notes":"Improved manuscript navigation."},{"version":"9.9.0"}]}"#;

#[test]
fn updates_registration_a01() {
    let server = Server::new();
    let history = server.url("/history");
    let mut fixture = Fixture::new(Some(server.url("/releases")));
    let project = fixture.workspace.project.id;

    fixture.click("Help");
    fixture.click("Check for Updates…");
    reply(server.accept(), &current(Some(&history)));
    fixture.shown(&format!("Scribbler {INSTALLED} is up to date."));
    fixture.dismiss();

    fixture.invoke();
    reply(server.accept(), &current(Some(&history)));
    fixture.shown(&format!("Scribbler {INSTALLED} is up to date."));
    let clicked = fixture.click("Version History");
    assert!(
        clicked
            .platform_output
            .commands
            .contains(&egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab(
                history
            )))
    );
    assert!(fixture.check.active.is_none());

    fixture.invoke();
    reply(server.accept(), NEWER);
    fixture.shown("Scribbler 9.10.0 is available.");
    assert!(center(&fixture.frame(vec![]), "Improved manuscript navigation.").is_some());
    fixture.dismiss();

    fixture.invoke();
    reply(server.accept(), &current(None));
    fixture.shown(&format!("Scribbler {INSTALLED} is up to date."));
    assert!(center(&fixture.frame(vec![]), "Version History").is_none());
    fixture.dismiss();
    assert_eq!(fixture.workspace.project.id, project);
    assert_eq!(
        fixture.workspace.project.items[0]
            .children
            .last()
            .unwrap()
            .title,
        "Unsaved field notes"
    );
    assert!(fixture.workspace.dirty());
}

#[test]
fn muc_t02() {
    let server = Server::new();
    let mut fixture = Fixture::new(Some(server.url("/releases")));
    fixture.invoke();
    let first = server.accept();
    fixture.pending();
    fixture.invoke();
    fixture.pending();
    server.assert_no_request();
    fixture.click("Cancel");
    assert!(fixture.check.active.is_none());

    fixture.invoke();
    let second = server.accept();
    reply(first, NEWER);
    fixture.pending();
    reply(second, &current(None));
    fixture.shown(&format!("Scribbler {INSTALLED} is up to date."));
    fixture.dismiss();
    server.assert_no_request();
}

#[test]
fn muc_t03() {
    let server = Server::new();
    let mut fixture = Fixture::new(Some(server.url("/releases")));
    fixture.invoke();
    drop(server.accept());
    fixture.shown("Could not retrieve Scribbler release information.");
    assert!(center(&fixture.frame(vec![]), "Retry").is_some());
    fixture.dismiss();

    fixture.invoke();
    reply(server.accept(), "{invalid");
    fixture.shown("The Scribbler release source returned invalid release information.");
    fixture.dismiss();

    fixture.invoke();
    reply(server.accept(), &current(None));
    fixture.shown(&format!("Scribbler {INSTALLED} is up to date."));
    fixture.dismiss();
}

#[test]
fn muc_t04() {
    let server = Server::new();
    let mut fixture = Fixture::new(None);
    fixture.invoke();
    assert!(matches!(
        fixture.check.active,
        Some((_, State::Complete(Outcome::Unavailable)))
    ));
    fixture.shown("Scribbler release information is unavailable.");
    fixture.dismiss();
    server.assert_no_request();

    fixture.check.source = Some(server.url("/releases"));
    fixture.invoke();
    reply(server.accept(), r#"{"releases":[]}"#);
    fixture.shown("Scribbler release information is unavailable.");
    fixture.dismiss();
}
