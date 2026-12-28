//! The egui front end: one tab per scenario or primitive panel, every one of them a thin view
//! over a [`gamut_icc_sandbox::panels`] function.
//!
//! Rendered images are cached as textures keyed on everything that produced them, and the
//! camera patch errors and gamut hulls beside their inputs, so a frame that changes nothing
//! recomputes nothing. Every cache is bounded by the discrete settings space except the CLUT
//! slice's, whose key carries continuous slider values; that one keeps only its latest entry.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Color32, ComboBox, TextureHandle, TextureOptions};
use egui_plot::{Legend, Line, Plot, Points, Polygon};
use gamut_cmm::{ClutInterpolation, PipelineOptimization};
use gamut_icc::RenderingIntent;
use gamut_icc_sandbox::formats::{self, Container};
use gamut_icc_sandbox::panels::{self, Display, INTENTS, Settings};
use gamut_icc_sandbox::photo::{self, Opened, Photo, Printer};
use gamut_icc_sandbox::profiles::{Battery, ProfileKind};
use gamut_icc_sandbox::scene;

/// The tabs, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Photo,
    Formats,
    Camera,
    Print,
    Inspector,
    Curves,
    Clut,
    Hull,
    Malformed,
    Conformance,
}

impl Tab {
    const ALL: [(Tab, &'static str); 10] = [
        (Tab::Photo, "Photo"),
        (Tab::Formats, "Formats"),
        (Tab::Camera, "Camera"),
        (Tab::Print, "Print"),
        (Tab::Inspector, "Tag inspector"),
        (Tab::Curves, "TRC curves"),
        (Tab::Clut, "CLUT viewer"),
        (Tab::Hull, "Gamut hull"),
        (Tab::Malformed, "Malformed profile"),
        (Tab::Conformance, "Conformance"),
    ];
}

/// The optimization levels offered, with display names.
const OPTIMIZATIONS: [(PipelineOptimization, &str); 5] = [
    (PipelineOptimization::None, "None (stage by stage)"),
    (PipelineOptimization::Collapse, "Collapse"),
    (PipelineOptimization::Precalculate, "Precalculate"),
    (PipelineOptimization::PrecalculateF32, "Precalculate (f32)"),
    (
        PipelineOptimization::PrecalculateFixed16,
        "Precalculate (16-bit fixed)",
    ),
];

/// The conformance cross-check's state.
enum Badge {
    /// Built without the `oracle` feature (always the case on wasm).
    #[cfg_attr(feature = "oracle", allow(dead_code))]
    Unavailable,
    /// The report, or why it could not run.
    #[cfg(feature = "oracle")]
    Ran(Result<gamut_icc_sandbox::conformance::Report, String>),
}

/// The application state.
pub struct SandboxApp {
    battery: Battery,
    display: Display,
    tab: Tab,
    settings: Settings,
    proofing_intent: RenderingIntent,
    print_source: ProfileKind,
    inspect_kind: ProfileKind,
    curve_kind: ProfileKind,
    clut_kind: ProfileKind,
    clut_tag: usize,
    clut_interpolation: ClutInterpolation,
    clut_axes: [usize; 2],
    clut_fixed: [f64; 4],
    hull_kinds: Vec<(ProfileKind, bool)>,
    hulls: HashMap<(ProfileKind, RenderingIntent), Result<panels::Hull, String>>,
    camera_errors: Option<[PatchErrors; 2]>,
    textures: HashMap<String, Result<TextureHandle, String>>,
    badge: Badge,
    /// Files on their way in: samples and drops, each a name and its bytes or an error.
    inbox: (Sender<Incoming>, Receiver<Incoming>),
    photos: Vec<Photo>,
    photo: usize,
    printers: Vec<Printer>,
    printer: usize,
    show_gamut: bool,
    file_errors: Vec<String>,
}

impl SandboxApp {
    /// Builds the battery, the display link and (with `oracle`) the conformance report.
    ///
    /// # Errors
    ///
    /// The battery or display link failing to build — a defect in the sandbox, reported rather
    /// than panicked on.
    pub fn new() -> Result<SandboxApp, String> {
        let battery = Battery::build().map_err(|e| e.to_string())?;
        let display = Display::new().map_err(|e| e.to_string())?;
        #[cfg(feature = "oracle")]
        let badge = Badge::Ran(gamut_icc_sandbox::conformance::run(&battery));
        #[cfg(not(feature = "oracle"))]
        let badge = Badge::Unavailable;
        let printers = battery
            .profile(ProfileKind::Printer)
            .map(|p| Printer {
                name: ProfileKind::Printer.name().to_owned(),
                profile: p.clone(),
            })
            .into_iter()
            .collect();
        Ok(SandboxApp {
            battery,
            display,
            tab: Tab::Photo,
            settings: Settings::default(),
            proofing_intent: RenderingIntent::MediaRelativeColorimetric,
            print_source: ProfileKind::DisplayP3,
            inspect_kind: ProfileKind::SrgbV2,
            curve_kind: ProfileKind::SrgbV2,
            clut_kind: ProfileKind::Printer,
            clut_tag: 0,
            clut_interpolation: ClutInterpolation::Tetrahedral,
            clut_axes: [0, 1],
            clut_fixed: [0.0; 4],
            hull_kinds: vec![
                (ProfileKind::SrgbV4, true),
                (ProfileKind::DisplayP3, true),
                (ProfileKind::CameraA, false),
                (ProfileKind::CameraB, false),
                (ProfileKind::Printer, true),
            ],
            hulls: HashMap::new(),
            camera_errors: None,
            textures: HashMap::new(),
            badge,
            inbox: mpsc::channel(),
            photos: Vec::new(),
            photo: 0,
            printers,
            printer: 0,
            show_gamut: false,
            file_errors: Vec::new(),
        })
    }

    /// Starts loading [`photo::SAMPLES`]: from the checkout natively, from the page's `samples/`
    /// directory in a browser.
    pub fn load_samples(&self, ctx: &egui::Context) {
        let sender = self.inbox.0.clone();
        let ctx = ctx.clone();
        let load = async move {
            for path in photo::SAMPLES {
                let name = path.rsplit('/').next().unwrap_or(path);
                let file = read_sample(path, name).await;
                // The receiver lives as long as the app.
                let _ = sender.send((name.to_owned(), file, Origin::Sample));
                ctx.request_repaint();
            }
        };
        run(load);
    }

    /// Takes in the files dropped this frame and those that finished loading.
    fn receive_files(&mut self, ui: &egui::Ui) {
        for file in ui.input(|i| i.raw.dropped_files.clone()) {
            let sender = self.inbox.0.clone();
            let ctx = ui.ctx().clone();
            run(async move {
                let name = file
                    .path()
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                #[cfg(target_arch = "wasm32")]
                let bytes = file.bytes_async().await;
                #[cfg(not(target_arch = "wasm32"))]
                let bytes = file.bytes();
                let _ = sender.send((name, bytes, Origin::Dropped));
                ctx.request_repaint();
            });
        }
        while let Ok((name, bytes, origin)) = self.inbox.1.try_recv() {
            let opened = bytes
                .map_err(|e| format!("{name}: {e}"))
                .and_then(|b| photo::open(&name, &b));
            match opened {
                Ok(Opened::Photo(p)) => {
                    self.photos.push(p);
                    if origin == Origin::Dropped {
                        self.photo = self.photos.len() - 1;
                    }
                }
                Ok(Opened::Printer(p)) => {
                    self.printers.push(p);
                    // The first real profile takes over from the synthetic one.
                    if origin == Origin::Dropped || self.printer == 0 {
                        self.printer = self.printers.len() - 1;
                    }
                }
                Err(e) => self.file_errors.push(e),
            }
            if origin == Origin::Dropped {
                self.tab = Tab::Photo;
            }
        }
    }

    fn photo_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("A photo, and how it would print");
        ui.label("Drop a JPEG, a PNG or an .icc profile anywhere on this page to use your own.");
        for e in &self.file_errors {
            ui.colored_label(Color32::from_rgb(200, 50, 50), e);
        }
        ui.horizontal_wrapped(|ui| {
            let names = self.photos.iter().map(|p| p.name.as_str());
            index_combo(ui, "photo", "Photo", &mut self.photo, names);
            let names = self.printers.iter().map(|p| p.name.as_str());
            index_combo(ui, "printer", "Print through", &mut self.printer, names);
            intent_combo(
                ui,
                "photo proofing intent",
                "Proof → display intent",
                &mut self.proofing_intent,
            );
            ui.checkbox(&mut self.show_gamut, "Mark colours that cannot print");
        });
        let (Some(photo), Some(printer)) =
            (self.photos.get(self.photo), self.printers.get(self.printer))
        else {
            ui.label("No photo loaded yet.");
            return;
        };
        ui.label(&photo.note);
        let (settings, proofing, display) = (self.settings, self.proofing_intent, &self.display);
        let (src, pixels) = (&photo.profile, &photo.rgb8);
        let dims = size(photo.width, photo.height);
        let key = format!("{} {} {settings:?}", self.photo, self.printer);
        let textures = &mut self.textures;
        ui.horizontal_wrapped(|ui| {
            let key_src = format!("photo src {} {settings:?}", self.photo);
            show_scaled(textures, ui, "On screen", key_src, 1.0, || {
                panels::to_display(src, display, pixels, settings)
                    .map(|o| (o, dims))
                    .map_err(|e| e.to_string())
            });
            if self.show_gamut {
                let caption = "Cannot print (magenta)";
                show_scaled(
                    textures,
                    ui,
                    caption,
                    format!("photo gamut {key}"),
                    1.0,
                    || {
                        let mask = panels::gamut_mask(src, &printer.profile, pixels, settings)
                            .map_err(|e| e.to_string())?;
                        let shown = panels::to_display(src, display, pixels, settings)
                            .map_err(|e| e.to_string())?;
                        Ok((mark(&shown, &mask), dims))
                    },
                );
            } else {
                let key = format!("photo proof {key} {proofing:?}");
                show_scaled(textures, ui, "Printed (soft proof)", key, 1.0, || {
                    let to = &printer.profile;
                    panels::proof_to_display(src, to, display, pixels, settings, proofing)
                        .map(|o| (o, dims))
                        .map_err(|e| e.to_string())
                });
            }
        });
    }

    /// The top bar: tabs, the shared rendering knobs, and the conformance badge.
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in Tab::ALL {
                ui.selectable_value(&mut self.tab, tab, name);
            }
        });
        ui.horizontal_wrapped(|ui| {
            intent_combo(ui, "intent", "Rendering intent", &mut self.settings.intent);
            ui.checkbox(&mut self.settings.bpc, "Black-point compensation");
            ComboBox::from_id_salt("optimization")
                .selected_text(
                    OPTIMIZATIONS
                        .iter()
                        .find(|(o, _)| *o == self.settings.optimization)
                        .map_or("", |(_, n)| n),
                )
                .show_ui(ui, |ui| {
                    for (o, name) in OPTIMIZATIONS {
                        ui.selectable_value(&mut self.settings.optimization, o, name);
                    }
                });
            ui.separator();
            self.badge_label(ui);
        });
    }

    /// The max-ΔE₀₀ badge.
    fn badge_label(&self, ui: &mut egui::Ui) {
        match &self.badge {
            Badge::Unavailable => {
                ui.label("lcms2 conformance: native `oracle` builds only");
            }
            #[cfg(feature = "oracle")]
            Badge::Ran(Ok(report)) => {
                let bound = gamut_icc_sandbox::conformance::BOUND;
                let (color, verdict) = if report.passes() {
                    (Color32::from_rgb(40, 160, 60), "pass")
                } else {
                    (Color32::from_rgb(200, 50, 50), "FAIL")
                };
                ui.colored_label(
                    color,
                    format!(
                        "vs lcms2: max ΔE₀₀ {:.2e} (bound {bound:.0e}) — {verdict}",
                        report.max_de00()
                    ),
                );
            }
            #[cfg(feature = "oracle")]
            Badge::Ran(Err(e)) => {
                ui.colored_label(Color32::from_rgb(200, 50, 50), format!("conformance: {e}"));
            }
        }
    }

    fn formats_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Same pixels, different embedded profiles");
        ui.label(
            "The chart is encoded with each profile attached, decoded back by the same crate, \
             the profile extracted from the container and parsed, and the pixels converted to \
             the display's sRGB by gamut-cmm.",
        );
        let settings = self.settings;
        for container in Container::ALL {
            ui.separator();
            ui.strong(container.name());
            ui.horizontal(|ui| {
                for kind in [ProfileKind::SrgbV2, ProfileKind::DisplayP3] {
                    let icc = &self.battery.get(kind).bytes;
                    let display = &self.display;
                    show_image(
                        &mut self.textures,
                        ui,
                        &format!("tagged {} ({} profile bytes)", kind.name(), icc.len()),
                        format!("formats {container:?} {kind:?} {settings:?}"),
                        || {
                            let pixels = scene::chart_rgb8();
                            let file = formats::encode(
                                container,
                                &pixels,
                                scene::WIDTH,
                                scene::HEIGHT,
                                icc,
                            )
                            .map_err(|e| e.to_string())?;
                            let decoded =
                                formats::decode(container, &file).map_err(|e| e.to_string())?;
                            let embedded = decoded.icc.ok_or("no embedded profile")?;
                            if embedded != *icc {
                                return Err("the extracted profile differs from the embedded one"
                                    .to_owned());
                            }
                            let profile = gamut_icc::IccProfile::parse(&embedded)
                                .map_err(|e| e.to_string())?;
                            let out =
                                panels::to_display(&profile, display, &decoded.rgb8, settings)
                                    .map_err(|e| e.to_string())?;
                            Ok((out, size(decoded.width, decoded.height)))
                        },
                    );
                }
            });
        }
    }

    fn camera_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("One raw capture, two camera profiles");
        ui.label(
            "The 16-bit linear raw values camera A's sensor records for the chart, interpreted \
             through camera A's own matrix/TRC profile and through camera B's CLUT profile.",
        );
        let settings = self.settings;
        ui.horizontal(|ui| {
            for kind in [ProfileKind::CameraA, ProfileKind::CameraB] {
                let display = &self.display;
                let profile = self.battery.profile(kind);
                show_image(
                    &mut self.textures,
                    ui,
                    kind.name(),
                    format!("camera {kind:?} {settings:?}"),
                    || {
                        let profile = profile.ok_or("profile did not parse")?;
                        panels::raw_to_display(profile, display, &scene::raw_rgb16(), settings)
                            .map(|out| (out, size(scene::WIDTH, scene::HEIGHT)))
                            .map_err(|e| e.to_string())
                    },
                );
            }
        });
        ui.separator();
        ui.strong("ΔE₀₀ to the scene, per patch (exposure undone, media-relative)");
        // Independent of every setting, so computed once.
        let battery = &self.battery;
        let errors = self.camera_errors.get_or_insert_with(|| {
            [ProfileKind::CameraA, ProfileKind::CameraB].map(|k| {
                battery
                    .profile(k)
                    .map(|p| panels::camera_patch_errors(p).map_err(|e| e.to_string()))
            })
        });
        egui::Grid::new("camera errors")
            .striped(true)
            .show(ui, |ui| {
                ui.label("patch");
                ui.label("camera A");
                ui.label("camera B");
                ui.end_row();
                for i in 0..scene::PATCHES.len() {
                    ui.label(format!("{}", i + 1));
                    for e in errors.iter() {
                        match e {
                            Some(Ok(v)) => ui.label(format!("{:.2}", v[i])),
                            Some(Err(err)) => ui.label(err.as_str()),
                            None => ui.label("—"),
                        };
                    }
                    ui.end_row();
                }
            });
    }

    fn print_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("CMYK print: separation, soft proof, gamut warning");
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("print source")
                .selected_text(self.print_source.name())
                .show_ui(ui, |ui| {
                    for kind in [ProfileKind::SrgbV2, ProfileKind::DisplayP3] {
                        ui.selectable_value(&mut self.print_source, kind, kind.name());
                    }
                });
            intent_combo(
                ui,
                "proofing intent",
                "Proof → display intent",
                &mut self.proofing_intent,
            );
        });
        let chart = size(scene::WIDTH, scene::HEIGHT);
        let settings = self.settings;
        let proofing = self.proofing_intent;
        let source = self.print_source;
        let (Some(src), Some(printer)) = (
            self.battery.profile(source),
            self.battery.profile(ProfileKind::Printer),
        ) else {
            ui.label("battery profile did not parse");
            return;
        };
        let display = &self.display;
        let textures = &mut self.textures;
        let key = format!("{source:?} {settings:?} {proofing:?}");
        ui.horizontal(|ui| {
            show_image(
                textures,
                ui,
                "Source on the display",
                format!("print src {key}"),
                || {
                    panels::to_display(src, display, &scene::chart_rgb8(), settings)
                        .map(|o| (o, chart))
                        .map_err(|e| e.to_string())
                },
            );
            show_image(
                textures,
                ui,
                "Soft proof",
                format!("print proof {key}"),
                || {
                    let pixels = scene::chart_rgb8();
                    panels::proof_to_display(src, printer, display, &pixels, settings, proofing)
                        .map(|o| (o, chart))
                        .map_err(|e| e.to_string())
                },
            );
            show_image(
                textures,
                ui,
                "Out of printer gamut (magenta)",
                format!("print gamut {key}"),
                || {
                    let pixels = scene::chart_rgb8();
                    let mask = panels::gamut_mask(src, printer, &pixels, settings)
                        .map_err(|e| e.to_string())?;
                    // The warning overlays the source as the display shows it.
                    let shown = panels::to_display(src, display, &pixels, settings)
                        .map_err(|e| e.to_string())?;
                    Ok((mark(&shown, &mask), chart))
                },
            );
        });
        ui.strong("Ink plates (coverage as grey: data, not colour)");
        ui.horizontal(|ui| {
            for (index, name) in ["Cyan", "Magenta", "Yellow", "Black"]
                .into_iter()
                .enumerate()
            {
                show_image(
                    textures,
                    ui,
                    name,
                    format!("print plate {index} {key}"),
                    || {
                        let cmyk = panels::separate(src, printer, &scene::chart_rgb8(), settings)
                            .map_err(|e| e.to_string())?;
                        let out = cmyk
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .flat_map(|p| [panels::to_u8(1.0 - p[index]); 3])
                            .collect();
                        Ok((out, chart))
                    },
                );
            }
        });
    }

    fn inspector_tab(&mut self, ui: &mut egui::Ui) {
        profile_combo(ui, "inspect", &mut self.inspect_kind, &ProfileKind::ALL);
        let entry = self.battery.get(self.inspect_kind);
        ui.label(format!("{} bytes", entry.bytes.len()));
        let Some(profile) = entry.profile() else {
            ui.label("This profile does not parse: see the Malformed profile tab.");
            return;
        };
        let view = panels::inspect(profile);
        egui::Grid::new("header").striped(true).show(ui, |ui| {
            for (field, value) in &view.header {
                ui.label(*field);
                ui.monospace(value);
                ui.end_row();
            }
        });
        if view.conformance.is_empty() {
            ui.label("validate(): every tag ICC.1:2022 §8 requires for this class is present.");
        }
        for issue in &view.conformance {
            ui.colored_label(Color32::from_rgb(200, 120, 0), issue);
        }
        if let Some(m) = view.colorants {
            ui.strong("Colorant matrix (rXYZ gXYZ bXYZ as columns, PCS D50)");
            matrix_grid(ui, "colorants", &m);
        }
        if let Some(w) = view.white {
            ui.monospace(format!("wtpt  {:.4} {:.4} {:.4}", w[0], w[1], w[2]));
        }
        if let Some(m) = view.chad {
            ui.strong("chad (Bradford adaptation to D50)");
            matrix_grid(ui, "chad", &m);
        }
        ui.strong("Tags");
        egui::Grid::new("tags").striped(true).show(ui, |ui| {
            for row in &view.tags {
                ui.monospace(&row.signature);
                ui.label(row.element);
                ui.label(&row.summary);
                ui.end_row();
            }
        });
    }

    fn curves_tab(&mut self, ui: &mut egui::Ui) {
        profile_combo(
            ui,
            "curves",
            &mut self.curve_kind,
            &[
                ProfileKind::SrgbV2,
                ProfileKind::SrgbV4,
                ProfileKind::DisplayP3,
                ProfileKind::CameraA,
            ],
        );
        let Some(profile) = self.battery.profile(self.curve_kind) else {
            return;
        };
        let curves = match panels::trc_curves(profile) {
            Ok(c) => c,
            Err(e) => {
                ui.label(e.to_string());
                return;
            }
        };
        for c in &curves {
            ui.monospace(format!(
                "{}  {} — monotonic: {}, max |f⁻¹(f(x)) − x|: {}",
                c.tag,
                c.encoding,
                c.monotonic,
                c.round_trip_error
                    .map_or("—".to_owned(), |e| format!("{e:.2e}"))
            ));
        }
        Plot::new("trc")
            .legend(Legend::default())
            .data_aspect(1.0)
            .height(420.0)
            .show(ui, |plot| {
                for c in &curves {
                    plot.line(Line::new(format!("{} f(x)", c.tag), c.forward.clone()));
                    if let Some(inv) = &c.inverse {
                        plot.line(Line::new(format!("{} f⁻¹(y)", c.tag), inv.clone()));
                    }
                }
            });
    }

    fn clut_tab(&mut self, ui: &mut egui::Ui) {
        profile_combo(
            ui,
            "clut",
            &mut self.clut_kind,
            &[ProfileKind::CameraB, ProfileKind::Printer],
        );
        let Some(profile) = self.battery.profile(self.clut_kind).cloned() else {
            return;
        };
        let tags = panels::clut_tags(&profile);
        if tags.is_empty() {
            ui.label("No CLUT in this profile.");
            return;
        }
        self.clut_tag = self.clut_tag.min(tags.len() - 1);
        ui.horizontal(|ui| {
            for (i, (name, _)) in tags.iter().enumerate() {
                ui.selectable_value(&mut self.clut_tag, i, name.as_str());
            }
        });
        let (name, clut) = &tags[self.clut_tag];
        let inputs = clut.grid_points.len();
        ui.horizontal(|ui| {
            ui.radio_value(
                &mut self.clut_interpolation,
                ClutInterpolation::Tetrahedral,
                "Tetrahedral",
            );
            ui.radio_value(
                &mut self.clut_interpolation,
                ClutInterpolation::Multilinear,
                "Multilinear",
            );
        });
        for (slot, label) in self.clut_axes.iter_mut().zip(["x axis", "y axis"]) {
            *slot = (*slot).min(inputs - 1);
            ui.horizontal(|ui| {
                ui.label(label);
                for axis in 0..inputs {
                    ui.radio_value(slot, axis, format!("input {axis}"));
                }
            });
        }
        for axis in 0..inputs {
            if !self.clut_axes.contains(&axis) {
                ui.add(
                    egui::Slider::new(&mut self.clut_fixed[axis], 0.0..=1.0)
                        .text(format!("input {axis}")),
                );
            }
        }
        if self.clut_axes[0] == self.clut_axes[1] {
            ui.label("Pick two different axes.");
            return;
        }
        const SIZE: usize = 128;
        let caption = format!(
            "{name}: grid {:?}, {} outputs, {SIZE}×{SIZE} interpolated",
            clut.grid_points, clut.output_channels
        );
        let key = format!(
            "{CLUT_KEY}{:?} {} {:?} {:?} {:?}",
            self.clut_kind, self.clut_tag, self.clut_interpolation, self.clut_axes, self.clut_fixed
        );
        // The slider values make this key continuous: drop every other slice so dragging does
        // not leave a texture behind per position.
        self.textures
            .retain(|k, _| !k.starts_with(CLUT_KEY) || *k == key);
        let display = &self.display;
        let (interpolation, axes, fixed) =
            (self.clut_interpolation, self.clut_axes, self.clut_fixed);
        show_image(&mut self.textures, ui, &caption, key, || {
            panels::clut_slice(clut, interpolation, axes[0], axes[1], &fixed, SIZE)
                .and_then(|s| panels::slice_rgb8(&s, &profile, display))
                .map(|rgb| (rgb, [SIZE, SIZE]))
                .map_err(|e| e.to_string())
        });
    }

    fn hull_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Device-surface samples converted to PCS in bulk, projected onto CIE 1931 xy; \
             round trips go PCS → device → PCS through the same profile.",
        );
        ui.horizontal_wrapped(|ui| {
            for (kind, on) in &mut self.hull_kinds {
                ui.checkbox(on, kind.name());
            }
        });
        let intent = self.settings.intent;
        for &(kind, on) in &self.hull_kinds {
            if let (true, Some(profile)) = (on, self.battery.profile(kind)) {
                self.hulls.entry((kind, intent)).or_insert_with(|| {
                    panels::gamut_hull(profile, intent).map_err(|e| e.to_string())
                });
            }
        }
        let hulls: Vec<_> = self
            .hull_kinds
            .iter()
            .filter(|(_, on)| *on)
            .filter_map(|&(kind, _)| Some((kind, self.hulls.get(&(kind, intent))?)))
            .collect();
        egui::Grid::new("hull stats").striped(true).show(ui, |ui| {
            ui.label("profile");
            ui.label("round trip max ΔE₀₀");
            ui.label("mean");
            ui.end_row();
            for (kind, hull) in &hulls {
                ui.label(kind.name());
                match hull {
                    Ok(h) => {
                        ui.label(
                            h.round_trip_max
                                .map_or("no PCS → device".to_owned(), |v| format!("{v:.2e}")),
                        );
                        ui.label(
                            h.round_trip_mean
                                .map_or(String::new(), |v| format!("{v:.2e}")),
                        );
                    }
                    Err(e) => {
                        ui.label(e.as_str());
                    }
                }
                ui.end_row();
            }
        });
        Plot::new("hull")
            .legend(Legend::default())
            .data_aspect(1.0)
            .height(480.0)
            .show(ui, |plot| {
                for (kind, hull) in &hulls {
                    if let Ok(h) = hull {
                        plot.polygon(Polygon::new(kind.name(), h.hull.clone()));
                        plot.points(
                            Points::new(format!("{} samples", kind.name()), h.points.clone())
                                .radius(1.0),
                        );
                    }
                }
            });
    }

    fn malformed_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("A truncated profile");
        let bytes = self.battery.get(ProfileKind::Truncated).bytes.clone();
        match panels::diagnose(&bytes) {
            Some(d) => {
                ui.colored_label(
                    Color32::from_rgb(200, 50, 50),
                    format!("Parse error: {}", d.message),
                );
                ui.label(format!(
                    "Header-declared size: {}; bytes present: {}",
                    d.declared_size.map_or("—".to_owned(), |s| s.to_string()),
                    d.actual_size
                ));
                ui.label(d.advice);
            }
            None => {
                ui.label("Unexpectedly parsed.");
            }
        }
        ui.separator();
        ui.label(
            "Embedded in a PNG, the bad profile does not stop the image: the container still \
             decodes, the profile is refused, and the pixels are shown untagged (as sRGB).",
        );
        let settings = self.settings;
        let display = &self.display;
        show_image(
            &mut self.textures,
            ui,
            "PNG with the truncated profile",
            format!("malformed {settings:?}"),
            || {
                let pixels = scene::chart_rgb8();
                let file =
                    formats::encode(Container::Png, &pixels, scene::WIDTH, scene::HEIGHT, &bytes)
                        .map_err(|e| e.to_string())?;
                let decoded = formats::decode(Container::Png, &file).map_err(|e| e.to_string())?;
                let profile = decoded
                    .icc
                    .and_then(|icc| gamut_icc::IccProfile::parse(&icc).ok())
                    .unwrap_or_else(|| display.profile.clone());
                panels::to_display(&profile, display, &decoded.rgb8, settings)
                    .map(|o| (o, size(decoded.width, decoded.height)))
                    .map_err(|e| e.to_string())
            },
        );
    }

    fn conformance_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Cross-check against Little-CMS");
        self.badge_label(ui);
        #[cfg(feature = "oracle")]
        if let Badge::Ran(Ok(report)) = &self.badge {
            ui.label(
                "gamut-cmm (f64, stage by stage) vs lcms2's full-precision path \
                 (TYPE_*_DBL, NOOPTIMIZE | NOCACHE), measured as ΔE₀₀ through the destination's \
                 lcms2 Lab lens.",
            );
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("conformance").striped(true).show(ui, |ui| {
                    for cell in &report.cells {
                        ui.label(format!("{} → {}", cell.src.name(), cell.dst.name()));
                        ui.label(format!("{:?}", cell.intent));
                        ui.label(if cell.bpc { "BPC" } else { "" });
                        ui.monospace(format!("{:.2e}", cell.max_de00));
                        ui.end_row();
                    }
                });
            });
        }
    }
}

/// The prefix of every CLUT-slice texture key.
const CLUT_KEY: &str = "clut ";

/// Rendered textures, keyed on everything that produced them; an entry is the texture or the
/// error that stopped it.
type Textures = HashMap<String, Result<TextureHandle, String>>;

/// One camera's per-patch ΔE₀₀, the error that stopped it, or `None` when its profile did not
/// parse.
type PatchErrors = Option<Result<Vec<f64>, String>>;

/// An image size as egui wants it.
fn size(width: u32, height: u32) -> [usize; 2] {
    [width as usize, height as usize]
}

/// Where a file came from: a dropped one is shown at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Sample,
    Dropped,
}

/// A file read: its name, its bytes or why they could not be read, and its origin.
type Incoming = (String, Result<Vec<u8>, String>, Origin);

/// Runs `task` in the browser's event loop.
#[cfg(target_arch = "wasm32")]
fn run(task: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(task);
}

/// Runs `task` to completion: natively it only reads files and never waits.
#[cfg(not(target_arch = "wasm32"))]
fn run(task: impl Future<Output = ()>) {
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    let _ = std::pin::pin!(task).poll(&mut context);
}

/// Fetches a sample from beside the page.
#[cfg(target_arch = "wasm32")]
async fn read_sample(_path: &str, name: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    let failed = |e: wasm_bindgen::JsValue| format!("{e:?}");
    let window = web_sys::window().ok_or("no window")?;
    let response = JsFuture::from(window.fetch_with_str(&format!("samples/{name}")))
        .await
        .map_err(failed)?;
    let response: web_sys::Response = response.dyn_into().map_err(failed)?;
    if !response.ok() {
        return Err(format!("sample not served (HTTP {})", response.status()));
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(failed)?)
        .await
        .map_err(failed)?;
    Ok(web_sys::js_sys::Uint8Array::new(&buffer).to_vec())
}

/// Reads a sample from the checkout.
#[cfg(not(target_arch = "wasm32"))]
async fn read_sample(path: &str, _name: &str) -> Result<Vec<u8>, String> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    std::fs::read(format!("{root}/{path}")).map_err(|e| format!("{path}: {e}"))
}

/// `rgb` with every pixel `mask` flags painted magenta.
fn mark(rgb: &[u8], mask: &[bool]) -> Vec<u8> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .zip(mask)
        .flat_map(|(&p, &out)| if out { [255, 0, 255] } else { p })
        .collect()
}

/// A selector over `names`, by index.
fn index_combo<'a>(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    index: &mut usize,
    names: impl Iterator<Item = &'a str> + Clone,
) {
    ui.label(label);
    ComboBox::from_id_salt(id)
        .selected_text(names.clone().nth(*index).unwrap_or("—"))
        .show_ui(ui, |ui| {
            for (i, name) in names.enumerate() {
                ui.selectable_value(index, i, name);
            }
        });
}

/// [`show_scaled`] at double size, for the small charts.
fn show_image(
    textures: &mut Textures,
    ui: &mut egui::Ui,
    caption: &str,
    key: String,
    make: impl FnOnce() -> Result<(Vec<u8>, [usize; 2]), String>,
) {
    show_scaled(textures, ui, caption, key, 2.0, make);
}

/// Draws the cached image for `key`, `scale` times its size, under `caption` — rendering it with
/// `make` (RGB8 pixels and their size) only on a cache miss. An error is drawn as text instead.
fn show_scaled(
    textures: &mut Textures,
    ui: &mut egui::Ui,
    caption: &str,
    key: String,
    scale: f32,
    make: impl FnOnce() -> Result<(Vec<u8>, [usize; 2]), String>,
) {
    let ctx = ui.ctx().clone();
    let texture = textures
        .entry(key.clone())
        .or_insert_with(|| {
            make().map(|(rgb, size)| {
                ctx.load_texture(
                    key,
                    egui::ColorImage::from_rgb(size, &rgb),
                    TextureOptions::NEAREST,
                )
            })
        })
        .clone();
    ui.vertical(|ui| {
        ui.label(caption);
        match texture {
            Ok(t) => {
                let size = t.resolution_vec2() * scale;
                ui.add(egui::Image::from_texture(&t).fit_to_exact_size(size));
            }
            Err(e) => {
                ui.colored_label(Color32::from_rgb(200, 50, 50), e);
            }
        }
    });
}

/// A rendering-intent selector.
fn intent_combo(ui: &mut egui::Ui, id: &str, label: &str, intent: &mut RenderingIntent) {
    ui.label(label);
    ComboBox::from_id_salt(id)
        .selected_text(
            INTENTS
                .iter()
                .find(|(i, _)| i == intent)
                .map_or("", |(_, n)| n),
        )
        .show_ui(ui, |ui| {
            for (i, name) in INTENTS {
                ui.selectable_value(intent, i, name);
            }
        });
}

/// A battery-profile selector over `kinds`.
fn profile_combo(ui: &mut egui::Ui, id: &str, kind: &mut ProfileKind, kinds: &[ProfileKind]) {
    ComboBox::from_id_salt(id)
        .selected_text(kind.name())
        .show_ui(ui, |ui| {
            for &k in kinds {
                ui.selectable_value(kind, k, k.name());
            }
        });
}

/// A 3×3 matrix as a grid.
fn matrix_grid(ui: &mut egui::Ui, id: &str, m: &[[f64; 3]; 3]) {
    egui::Grid::new(id).show(ui, |ui| {
        for row in m {
            for v in row {
                ui.monospace(format!("{v:9.5}"));
            }
            ui.end_row();
        }
    });
}

impl eframe::App for SandboxApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl SandboxApp {
    /// One frame of the whole window — the [`eframe::App::ui`] body, separate so a test can
    /// drive it without an `eframe::Frame`.
    fn draw(&mut self, ui: &mut egui::Ui) {
        self.receive_files(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            self.top_bar(ui);
            ui.separator();
            egui::ScrollArea::both().show(ui, |ui| match self.tab {
                Tab::Photo => self.photo_tab(ui),
                Tab::Formats => self.formats_tab(ui),
                Tab::Camera => self.camera_tab(ui),
                Tab::Print => self.print_tab(ui),
                Tab::Inspector => self.inspector_tab(ui),
                Tab::Curves => self.curves_tab(ui),
                Tab::Clut => self.clut_tab(ui),
                Tab::Hull => self.hull_tab(ui),
                Tab::Malformed => self.malformed_tab(ui),
                Tab::Conformance => self.conformance_tab(ui),
            });
        });
    }
}

/// The window size the native build opens at.
#[cfg(not(target_arch = "wasm32"))]
pub const WINDOW: egui::Vec2 = egui::Vec2::new(1100.0, 800.0);

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tab draws headlessly, and every image it asks for renders: no tab's pipeline
    /// fails at its default settings, nor at each intent with BPC on — the acceptance criterion
    /// that no scenario runs with a code path stubbed.
    #[test]
    fn every_tab_renders_every_image() {
        let ctx = egui::Context::default();
        let mut app = SandboxApp::new().expect("the app builds");
        // A synthesized file through the inbox, so the test needs no sample submodule.
        let icc = &app.battery.get(ProfileKind::DisplayP3).bytes;
        let chart = scene::chart_rgb8();
        let file = formats::encode(Container::Jpeg, &chart, scene::WIDTH, scene::HEIGHT, icc);
        let file = file.map_err(|e| e.to_string());
        let incoming = ("chart.jpg".to_owned(), file, Origin::Dropped);
        app.inbox
            .0
            .send(incoming)
            .expect("the app holds the receiver");
        let mut frames = Vec::new();
        for (intent, _) in INTENTS {
            frames.push(Settings {
                intent,
                bpc: true,
                ..Settings::default()
            });
        }
        frames.push(Settings::default());
        for settings in frames {
            app.settings = settings;
            for (tab, gamut) in Tab::ALL
                .map(|(t, _)| (t, false))
                .into_iter()
                .chain([(Tab::Photo, true)])
            {
                app.tab = tab;
                app.show_gamut = gamut;
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.draw(ui));
                // No renderer consumes the uploads here.
                output.textures_delta.clear();
            }
        }
        let failures: Vec<_> = app
            .textures
            .iter()
            .filter_map(|(key, t)| t.as_ref().err().map(|e| format!("{key}: {e}")))
            .collect();
        assert!(failures.is_empty(), "{failures:#?}");
        assert!(app.file_errors.is_empty(), "{:?}", app.file_errors);
        // Photo 3, formats 4, camera 2, print 7 and malformed 1 per settings; the CLUT slice does not
        // depend on them, so it renders once.
        assert_eq!(app.textures.len(), 17 * 5 + 1);
    }

    /// Dragging a CLUT slider replaces the slice's texture rather than adding one per
    /// position.
    #[test]
    fn clut_slider_keeps_one_slice_texture() {
        let ctx = egui::Context::default();
        let mut app = SandboxApp::new().expect("the app builds");
        app.tab = Tab::Clut;
        let mut keys = Vec::new();
        for v in [0.1, 0.2, 0.3] {
            app.clut_fixed[2] = v;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.draw(ui));
            output.textures_delta.clear();
            keys.extend(
                app.textures
                    .keys()
                    .filter(|k| k.starts_with(CLUT_KEY))
                    .cloned(),
            );
        }
        assert_eq!(keys.len(), 3, "one slice per frame");
        assert_eq!(
            keys.iter().collect::<std::collections::HashSet<_>>().len(),
            3
        );
    }
}
