use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use scribbler::{interchange::HtmlImportMode, project::Project, web_archive::Archive};

use super::*;

struct Server {
    origin: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let log = requests.clone();
        let shutdown = stop.clone();
        let worker = thread::spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &log),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        Self {
            origin,
            requests,
            stop,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.origin, path)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<String>>) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let path = match read_request_path(BufReader::new(&stream)) {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::ConnectionReset
            ) =>
        {
            return;
        }
        Err(error) => panic!("failed to read fixture request: {error}"),
    };
    log.lock().unwrap().push(path.clone());
    let response = match path.as_str() {
        "/notes?leaf=17" => ("200 OK", "Content-Type: text/html\r\n", b"<title>Herbarium Notes</title><p>Pressed leaves.</p>".to_vec()),
        "/start?from=menu" => ("302 Found", "Location: /field/landed?sample=3\r\n", Vec::new()),
        "/field/landed?sample=3" => ("200 OK", "Content-Type: text/html\r\n", b"<title>Field catalog</title><link rel='icon' href='/favicon.ico'><p>Landed catalog.</p><img src='specimen.png?v=2'><img src='http://127.0.0.1:1/forbidden'>".to_vec()),
        "/field/specimen.png?v=2" => {
            let mut image = io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(7, 5).write_to(&mut image, image::ImageFormat::Png).unwrap();
            ("200 OK", "Content-Type: image/png\r\n", image.into_inner())
        }
        "/missing" => ("404 Not Found", "Content-Type: text/html; charset=UTF-8\r\n", b"<title>Missing catalog</title><p>The catalog moved.</p>".to_vec()),
        "/drop" => return,
        "/slow" => {
            thread::sleep(Duration::from_millis(550));
            ("200 OK", "Content-Type: text/html\r\n", b"<title>Late page</title>".to_vec())
        }
        "/editable" => ("200 OK", "Content-Type: text/html\r\n", b"<title>Editable notes</title><p><strong>Bold</strong> and <em>italic</em>.</p>".to_vec()),
        _ => ("404 Not Found", "Content-Type: text/plain\r\n", b"Missing resource.".to_vec()),
    };
    let (status, headers, body) = response;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

fn read_request_path(mut reader: impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let Some(path) = line.split_ascii_whitespace().nth(1).map(str::to_owned) else {
        return Ok(None);
    };
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" {
            return Ok(Some(path));
        }
    }
}

struct Fixture {
    ctx: egui::Context,
    workspace: Workspace,
    research: Uuid,
    folder: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == crate::Kind::Research)
            .unwrap()
            .id;
        workspace.selected = Some(research);
        let folder = std::env::temp_dir().join(format!("scribbler-acquire-{}", Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        Self {
            ctx: egui::Context::default(),
            workspace,
            research,
            folder,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                self.workspace.web_page_import_dialog(ui.ctx());
            },
        )
    }

    fn submit(&mut self, url: String, title: &str) {
        self.workspace.start_web_page_import();
        let Some(Import::Form {
            address,
            title: input_title,
            ..
        }) = &mut self.workspace.web_page_import
        else {
            panic!("missing import form");
        };
        *address = url;
        *input_title = title.to_owned();
        self.frame(Vec::new());
        let output = self.frame(Vec::new());
        let pos = label(&output, "Import")
            .expect("visible Import button")
            .center();
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        let mouse = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![mouse(true)]);
        self.frame(vec![mouse(false)]);
        assert!(matches!(
            self.workspace.web_page_import,
            Some(Import::Progress(_))
        ));
    }

    fn finish(&mut self) {
        wait_until(|| {
            self.frame(Vec::new());
            self.workspace.web_page_import.is_none()
        });
    }

    fn cancel(&mut self) {
        self.frame(Vec::new());
        self.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(self.workspace.web_page_import.is_none());
        self.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn reopen(&mut self) {
        let file = self.folder.join("notes.scbr");
        self.workspace.project.write(&file).unwrap();
        self.workspace.project = Project::read(file).unwrap();
    }

    fn children(&self) -> &[crate::Item] {
        &self.workspace.project.get(self.research).unwrap().children
    }

    fn item(&self) -> &crate::Item {
        let id = self.workspace.selected.unwrap();
        let item = self.children().last().unwrap();
        assert_eq!(item.id, id);
        item
    }

    fn archive(&self) -> Archive {
        let bytes = STANDARD
            .decode(&self.item().attachments[0].data_base64)
            .unwrap();
        Archive::parse(&bytes).unwrap()
    }

    fn draw_page(&mut self) -> egui::FullOutput {
        let id = self.item().id;
        self.ctx.run_ui(Default::default(), |ui| {
            assert!(self.workspace.media_viewer.draw(
                ui,
                self.workspace.project.get(id).unwrap(),
                false
            ));
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "condition timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

fn label(output: &egui::FullOutput, caption: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().trim() == caption => {
            Some(text.visual_bounding_rect())
        }
        _ => None,
    })
}

#[test]
fn web_page_acquisition_a01_url_title_and_offline_reopen() {
    let server = Server::new();
    let mut fixture = Fixture::new();
    let address = server.url("/notes?leaf=17");
    fixture.workspace.preferences.web_import.html = HtmlImportMode::Text;
    fixture.submit(address.clone(), "");
    fixture.finish();
    assert!(
        fixture.workspace.problem.is_none(),
        "{:?}",
        fixture.workspace.problem
    );
    assert_eq!(fixture.item().title, "Herbarium Notes");
    assert_eq!(*server.requests.lock().unwrap(), ["/notes?leaf=17"]);
    drop(server);
    fixture.reopen();
    assert_eq!(fixture.archive().original_url(), Some(address.as_str()));
    assert!(label(&fixture.draw_page(), "Pressed leaves.").is_some());
}

#[test]
fn web_page_acquisition_a02_redirect_title_override_and_offline_image() {
    let server = Server::new();
    let mut fixture = Fixture::new();
    let address = server.url("/start?from=menu");
    let landed = server.url("/field/landed?sample=3");
    let image = server.url("/field/specimen.png?v=2");
    fixture.submit(address.clone(), "Specimen reference");
    fixture.finish();
    assert!(
        fixture.workspace.problem.is_none(),
        "{:?}",
        fixture.workspace.problem
    );
    assert_eq!(fixture.item().title, "Specimen reference");
    assert_eq!(
        *server.requests.lock().unwrap(),
        [
            "/start?from=menu",
            "/field/landed?sample=3",
            "/field/specimen.png?v=2",
        ]
    );
    drop(server);
    fixture.reopen();
    let archive = fixture.archive();
    assert_eq!(archive.original_url(), Some(address.as_str()));
    assert_eq!(archive.main.url.unwrap().as_str(), landed);
    assert!(
        fixture
            .archive()
            .resource(&image.parse().unwrap())
            .is_some()
    );
    let output = fixture.draw_page();
    assert!(
        output
            .textures_delta
            .set
            .iter()
            .any(|(_, texture)| texture.image.size() == [7, 5])
    );
}

#[test]
fn web_page_acquisition_a03_html_error_page_and_transport_failure() {
    let server = Server::new();
    let mut fixture = Fixture::new();
    fixture.submit(server.url("/missing"), "");
    fixture.finish();
    assert!(
        fixture.workspace.problem.is_none(),
        "{:?}",
        fixture.workspace.problem
    );
    assert_eq!(fixture.item().title, "Missing catalog");
    assert!(
        fixture
            .archive()
            .main
            .html()
            .unwrap()
            .contains("The catalog moved.")
    );
    fixture.workspace.selected = Some(fixture.research);
    fixture.submit(server.url("/drop"), "");
    fixture.finish();
    let diagnostic = fixture.workspace.problem.as_deref().unwrap();
    eprintln!("Dropped response diagnostic: {diagnostic}");
    assert!(diagnostic.starts_with("Could not import web page. Web page download failed (curl"));
    assert_eq!(*server.requests.lock().unwrap(), ["/missing", "/drop"]);
    fixture.reopen();
    assert_eq!(fixture.children().len(), 1);
}

#[test]
fn web_page_acquisition_a04_cancel_and_editable_import() {
    let server = Server::new();
    let mut fixture = Fixture::new();
    let original = fixture.workspace.project.clone();
    fixture.workspace.start_web_page_import();
    fixture.cancel();
    assert_eq!(fixture.workspace.project, original);
    assert!(server.requests.lock().unwrap().is_empty());

    fixture.submit(server.url("/slow"), "");
    wait_until(|| !server.requests.lock().unwrap().is_empty());
    fixture.cancel();
    assert_eq!(fixture.workspace.project, original);
    thread::sleep(Duration::from_millis(650));
    fixture.frame(Vec::new());
    assert_eq!(fixture.workspace.project, original);

    fixture
        .workspace
        .preferences
        .web_import
        .convert_archives_to_text = true;
    fixture.submit(server.url("/editable"), "");
    fixture.finish();
    assert!(
        fixture.workspace.problem.is_none(),
        "{:?}",
        fixture.workspace.problem
    );
    let id = fixture.item().id;
    assert!(fixture.item().attachments.is_empty());
    assert_eq!(fixture.item().text, "Bold and italic.");
    let rich = fixture.item().rich_text.as_ref().unwrap();
    assert!(rich.format_at(0).bold);
    assert!(rich.format_at(9).italic);

    let editor =
        |workspace: &mut Workspace, ui: &mut egui::Ui| workspace.edit_text_item(ui, id, false);
    let output = fixture
        .ctx
        .run_ui(Default::default(), |ui| editor(&mut fixture.workspace, ui));
    let position = label(&output, "Bold and italic.")
        .expect("editor body")
        .center();
    let mouse = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(position), mouse(true)],
        vec![mouse(false)],
        vec![egui::Event::Text(" changed ".into())],
    ] {
        let _ = fixture.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| editor(&mut fixture.workspace, ui),
        );
    }
    let edited = fixture.item().text.clone();
    assert!(edited.contains(" changed "), "{edited}");
    fixture.reopen();
    assert_eq!(fixture.item().text, edited);
    assert_eq!(fixture.children().len(), 1);
}
