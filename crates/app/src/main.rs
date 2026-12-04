mod theme;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use ferrum_core::{
    format_utc,
    history::{self, Entry, Status},
    monitor::{self, Sampler, Snapshot},
    platform::SystemInfo,
    tweaks::{self, Current, Risk, Tweak, Values},
};
use gpui::{
    AnyElement, App, Application, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, relative, size, uniform_list,
};
use theme::{Theme, badge, button, card, kv, meter, primary};

const INTERVALS: [u64; 3] = [1, 2, 5];
const HISTORY_LEN: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Processes,
    Tweaks,
    History,
}

const PAGES: [(Page, &str); 4] = [
    (Page::Overview, "Overview"),
    (Page::Processes, "Processes"),
    (Page::Tweaks, "Tweaks"),
    (Page::History, "History"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Cpu,
    Mem,
    Name,
    Pid,
}

enum Confirm {
    Kill(u32, String),
    Apply { id: String, value: String },
}

struct Ferrum {
    page: Page,
    dark: bool,
    accent: usize,
    focus: FocusHandle,
    info: SystemInfo,
    sampler: Arc<Mutex<Sampler>>,
    snap: Snapshot,
    cpu_hist: VecDeque<f32>,
    interval: usize,
    filter: String,
    sort: Sort,
    visible: Vec<usize>,
    selected: Option<u32>,
    confirm: Option<Confirm>,
    status: Option<(String, bool)>,
    tweaks: Vec<Tweak>,
    current: Vec<Current>,
    pending: HashMap<String, String>,
    dry_run: bool,
    busy: bool,
    history: Vec<Entry>,
}

impl Ferrum {
    fn new(sampler: Sampler, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let info = SystemInfo::detect(&sampler.sys);
        let tweaks = tweaks::discover(std::path::Path::new("/"));
        let current = tweaks.iter().map(Tweak::current).collect();
        let sampler = Arc::new(Mutex::new(sampler));
        Self::start_polling(cx);
        Self {
            page: Page::Overview,
            dark: true,
            accent: 0,
            focus,
            info,
            sampler,
            snap: Snapshot::default(),
            cpu_hist: VecDeque::with_capacity(HISTORY_LEN),
            interval: 0,
            filter: String::new(),
            sort: Sort::Cpu,
            visible: Vec::new(),
            selected: None,
            confirm: None,
            status: None,
            tweaks,
            current,
            pending: HashMap::new(),
            dry_run: true,
            busy: false,
            history: history::load(),
        }
    }

    /// Samples on the background executor at the user's interval; the UI thread only swaps in results.
    fn start_polling(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((sampler, procs, secs)) = this.update(cx, |t, _| {
                    (t.sampler.clone(), t.page == Page::Processes, INTERVALS[t.interval])
                }) else {
                    break;
                };
                let snap = cx
                    .background_executor()
                    .spawn(async move { sampler.lock().ok().map(|mut s| s.sample(procs)) })
                    .await;
                let alive = this.update(cx, |t, cx| {
                    if let Some(s) = snap {
                        t.take_snapshot(s);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(secs)).await;
            }
        })
        .detach();
    }

    fn take_snapshot(&mut self, mut s: Snapshot) {
        if self.cpu_hist.len() == HISTORY_LEN {
            self.cpu_hist.pop_front();
        }
        self.cpu_hist.push_back(s.cpu_total);
        if s.procs.is_empty() && self.page == Page::Processes {
            s.procs = std::mem::take(&mut self.snap.procs);
        }
        self.snap = s;
        self.sort_procs();
    }

    fn sort_procs(&mut self) {
        let p = &mut self.snap.procs;
        match self.sort {
            Sort::Cpu => p.sort_by(|a, b| b.cpu.total_cmp(&a.cpu)),
            Sort::Mem => p.sort_by_key(|x| std::cmp::Reverse(x.mem)),
            Sort::Name => p.sort_by_cached_key(|x| x.name.to_lowercase()),
            Sort::Pid => p.sort_by_key(|x| x.pid),
        }
    }

    fn go(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.filter.clear();
            self.confirm = None;
            if page == Page::Tweaks {
                self.refresh_tweaks();
            }
        }
    }

    fn refresh_tweaks(&mut self) {
        self.current = self.tweaks.iter().map(Tweak::current).collect();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "1" => self.go(Page::Overview),
                "2" => self.go(Page::Processes),
                "3" => self.go(Page::Tweaks),
                "4" => self.go(Page::History),
                "t" => self.dark = !self.dark,
                _ => return,
            }
        } else {
            match k.key.as_str() {
                "escape" => {
                    if self.confirm.take().is_none() {
                        self.filter.clear();
                    }
                }
                "backspace" => {
                    self.filter.pop();
                }
                _ => match &k.key_char {
                    Some(c)
                        if matches!(self.page, Page::Processes | Page::Tweaks) && !c.chars().any(char::is_control) =>
                    {
                        self.filter.push_str(c)
                    }
                    _ => return,
                },
            }
        }
        cx.notify();
    }

    fn request_apply(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        if self.dry_run {
            self.run_apply(id, value, cx);
        } else {
            self.confirm = Some(Confirm::Apply { id, value });
        }
    }

    fn run_apply(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        let Some(t) = self.tweaks.iter().find(|t| t.id == id).cloned() else {
            return;
        };
        let dry = self.dry_run;
        self.busy = true;
        self.confirm = None;
        cx.spawn(async move |this, cx| {
            let (entry, saved) = cx
                .background_executor()
                .spawn(async move {
                    let e = history::apply(&t, &value, dry);
                    let saved = history::append(&e);
                    (e, saved)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.status = Some(match (&entry.status, saved) {
                    (_, Err(e)) => (format!("Could not save history: {e}"), true),
                    (Status::Failed(e), _) => (format!("{}: failed: {e}", entry.tweak_name), true),
                    (Status::DryRun, _) => (
                        format!(
                            "Dry run: {} would change from {} to {}. Nothing written.",
                            entry.tweak_name, entry.before, entry.requested
                        ),
                        false,
                    ),
                    (Status::Applied, _) => (format!("{} set to {} (verified)", entry.tweak_name, entry.after), false),
                });
                this.pending.remove(&entry.tweak_id);
                this.history.push(entry);
                this.refresh_tweaks();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn kill(&mut self, pid: u32) {
        self.confirm = None;
        self.status = Some(match monitor::terminate(pid) {
            Ok(()) => (format!("Sent SIGTERM to PID {pid}"), false),
            Err(e) => (format!("PID {pid}: {e}"), true),
        });
    }
}

fn bytes(n: f64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0} {}", U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

fn uptime(s: u64) -> String {
    format!("{}d {}h {}m", s / 86_400, s % 86_400 / 3600, s % 3600 / 60)
}

fn frac(a: u64, b: u64) -> f32 {
    if b == 0 { 0.0 } else { a as f32 / b as f32 }
}

impl Ferrum {
    fn sidebar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let accent_name = theme::ACCENTS[self.accent % theme::ACCENTS.len()].0;
        div()
            .w(px(200.))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .p_3()
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .pb_3()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Ferrum"),
                    )
                    .children(PAGES.iter().enumerate().map(|(i, (page, name))| {
                        let page = *page;
                        let active = self.page == page;
                        let (hover, accent) = (t.raised, t.accent);
                        div()
                            .id(i)
                            .flex()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .when(active, |d| d.bg(accent.opacity(0.15)).text_color(accent))
                            .hover(move |s| s.bg(hover))
                            .child(*name)
                            .child(div().text_xs().text_color(t.muted).child(format!("Ctrl+{}", i + 1)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.go(page);
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_xs()
                    .child(
                        button(
                            t,
                            "theme",
                            if self.dark {
                                "Dark theme (Ctrl+T)"
                            } else {
                                "Light theme (Ctrl+T)"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dark = !this.dark;
                            cx.notify();
                        })),
                    )
                    .child(
                        button(t, "accent", format!("Accent: {accent_name}")).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.accent = (this.accent + 1) % theme::ACCENTS.len();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button(t, "interval", format!("Refresh: {}s", INTERVALS[self.interval])).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.interval = (this.interval + 1) % INTERVALS.len();
                                cx.notify();
                            },
                        )),
                    ),
            )
    }

    fn header(&self, t: &Theme) -> impl IntoElement {
        let title = PAGES.iter().find(|(p, _)| *p == self.page).map_or("", |(_, n)| n);
        let searchable = matches!(self.page, Page::Processes | Page::Tweaks);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_4()
            .h(px(48.))
            .flex_none()
            .border_b_1()
            .border_color(t.border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .when(searchable, |d| {
                d.child(
                    div()
                        .w(px(320.))
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(t.raised)
                        .border_1()
                        .border_color(t.border)
                        .when(self.filter.is_empty(), |d| {
                            d.text_color(t.muted).child("Type to filter, Esc clears")
                        })
                        .when(!self.filter.is_empty(), |d| d.child(format!("{}▏", self.filter))),
                )
            })
    }

    fn status_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = |color, msg: String| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .mx_4()
                .mt_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(t.raised)
                .border_1()
                .border_color(color)
                .child(msg)
        };
        match &self.confirm {
            Some(Confirm::Kill(pid, name)) => {
                let pid = *pid;
                Some(
                    bar(
                        t.danger,
                        format!("Send SIGTERM to {name} (PID {pid})? Unsaved work in it may be lost."),
                    )
                    .child(
                        button(t, "yes", "End process")
                            .text_color(t.danger)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.kill(pid);
                                cx.notify();
                            })),
                    )
                    .child(button(t, "no", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })))
                    .into_any_element(),
                )
            }
            Some(Confirm::Apply { id, value }) => {
                let (id, value) = (id.clone(), value.clone());
                let n = self.tweaks.iter().find(|x| x.id == id).map_or(0, |x| x.targets().len());
                Some(
                    bar(t.warn, format!("Write {value:?} to {n} kernel file(s) for {id} as root via pkexec? Runtime only: resets at reboot."))
                        .child(primary(t, "yes", "Authorize and apply").on_click(cx.listener(move |this, _, _, cx| {
                            this.run_apply(id.clone(), value.clone(), cx);
                            cx.notify();
                        })))
                        .child(button(t, "no", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })))
                        .into_any_element(),
                )
            }
            None => self.status.as_ref().map(|(msg, err)| {
                bar(if *err { t.danger } else { t.border }, msg.clone())
                    .child(div().flex_1())
                    .child(
                        button(t, "dismiss", "Dismiss")
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }),
        }
    }

    fn overview(&self, t: &Theme) -> impl IntoElement {
        let s = &self.snap;
        let i = &self.info;
        let cores = match i.physical_cores {
            Some(p) => format!("{p} cores / {} threads", i.logical_cores),
            None => format!("{} threads", i.logical_cores),
        };
        let accent = t.accent;
        let cpu = card(t, "CPU")
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(i.cpu_brand.clone()),
            )
            .child(kv(t, "Topology", cores))
            .child(kv(t, "Usage", format!("{:.1}%", s.cpu_total)))
            .child(kv(t, "Frequency (max core)", format!("{} MHz", s.freq_mhz)))
            .child(kv(
                t,
                "Temperature",
                s.cpu_temp_c.map_or("unavailable".into(), |c| format!("{c:.0} °C")),
            ))
            .child(
                div()
                    .h(px(64.))
                    .flex()
                    .items_end()
                    .gap(px(1.))
                    .p_1()
                    .rounded_md()
                    .bg(t.raised)
                    .children((0..HISTORY_LEN.saturating_sub(self.cpu_hist.len())).map(|_| div().flex_1()))
                    .children(self.cpu_hist.iter().map(|v| {
                        div()
                            .flex_1()
                            .rounded_sm()
                            .bg(accent)
                            .h(relative((v / 100.0).clamp(0.01, 1.0)))
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted)
                    .child(format!("Last {HISTORY_LEN} samples")),
            )
            .child(div().flex().flex_wrap().gap_1().children(s.per_core.iter().map(|u| {
                div()
                    .w(px(14.))
                    .h(px(28.))
                    .flex()
                    .items_end()
                    .rounded_sm()
                    .bg(t.raised)
                    .child(
                        div()
                            .w_full()
                            .rounded_sm()
                            .bg(accent)
                            .h(relative((u / 100.0).clamp(0.0, 1.0))),
                    )
            })));

        let mem = card(t, "Memory")
            .child(kv(
                t,
                "RAM",
                format!("{} / {}", bytes(s.mem_used as f64), bytes(s.mem_total as f64)),
            ))
            .child(meter(t, frac(s.mem_used, s.mem_total), accent))
            .child(kv(
                t,
                "Swap",
                if s.swap_total == 0 {
                    "none".into()
                } else {
                    format!("{} / {}", bytes(s.swap_used as f64), bytes(s.swap_total as f64))
                },
            ))
            .when(s.swap_total > 0, |d| {
                d.child(meter(t, frac(s.swap_used, s.swap_total), t.warn))
            });

        let net = card(t, "Network (all interfaces except lo)")
            .child(kv(t, "Download", format!("{}/s", bytes(s.net_rx_bps))))
            .child(kv(t, "Upload", format!("{}/s", bytes(s.net_tx_bps))));

        let system = card(t, "System")
            .child(kv(t, "OS", i.os.clone()))
            .child(kv(t, "Kernel", i.kernel.clone()))
            .child(kv(t, "Host", i.host.clone()))
            .child(kv(t, "Uptime", uptime(s.uptime_secs)))
            .child(kv(t, "Init system", i.init.unwrap_or("unknown")))
            .child(kv(t, "Display server", i.display.unwrap_or("unknown")))
            .child(kv(
                t,
                "Package managers",
                if i.package_managers.is_empty() {
                    "none found".into()
                } else {
                    i.package_managers.join(", ")
                },
            ));

        let disks = card(t, "Storage").children(s.disks.iter().map(|d| {
            let used = d.total.saturating_sub(d.available);
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(kv(t, "", format!("{} ({})", d.mount, d.fs)))
                .child(meter(t, frac(used, d.total), accent))
                .child(div().text_xs().text_color(t.muted).child(format!(
                    "{} free of {}",
                    bytes(d.available as f64),
                    bytes(d.total as f64)
                )))
        }));

        let col = || div().flex().flex_col().gap_3().flex_1().min_w(px(300.));
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(col().child(cpu).child(net))
            .child(col().child(mem).child(system).child(disks))
    }

    fn processes(&mut self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let f = self.filter.to_lowercase();
        self.visible = self
            .snap
            .procs
            .iter()
            .enumerate()
            .filter(|(_, p)| f.is_empty() || p.name.to_lowercase().contains(&f) || p.pid.to_string().starts_with(&f))
            .map(|(i, _)| i)
            .collect();

        let col = |id: &'static str, label: &'static str, sort: Sort, w: f32, this: &Self| {
            let active = this.sort == sort;
            div()
                .id(id)
                .w(px(w))
                .cursor_pointer()
                .when(active, |d| d.text_color(t.accent))
                .child(if active { format!("{label} ▾") } else { label.into() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sort = sort;
                    this.sort_procs();
                    cx.notify();
                }))
        };
        let selected = self
            .selected
            .and_then(|pid| self.snap.procs.iter().find(|p| p.pid == pid))
            .cloned();
        let count = self.visible.len();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_color(t.muted)
                            .child(format!("{count} of {} processes", self.snap.procs.len())),
                    )
                    .child(div().flex_1())
                    .when_some(selected, |d, p| {
                        let (pid, name) = (p.pid, p.name.clone());
                        d.child(format!("Selected: {} (PID {})", p.name, p.pid)).child(
                            button(t, "end", "End process…")
                                .text_color(t.danger)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm = Some(Confirm::Kill(pid, name.clone()));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(t.muted)
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().flex_1().child(col("h-name", "NAME", Sort::Name, 200., self)))
                    .child(col("h-pid", "PID", Sort::Pid, 90., self))
                    .child(col("h-cpu", "CPU %", Sort::Cpu, 90., self))
                    .child(col("h-mem", "MEMORY", Sort::Mem, 110., self)),
            )
            .child(
                uniform_list(
                    "procs",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        let t = Theme::new(this.dark, this.accent);
                        range
                            .filter_map(|ix| {
                                let p = this.snap.procs.get(*this.visible.get(ix)?)?;
                                let pid = p.pid;
                                let sel = this.selected == Some(pid);
                                let hover = t.raised;
                                Some(
                                    div()
                                        .id(("proc", pid as usize))
                                        .flex()
                                        .px_2()
                                        .py(px(3.))
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .when(sel, |d| d.bg(t.accent.opacity(0.18)))
                                        .hover(move |s| s.bg(hover))
                                        .child(div().flex_1().truncate().child(p.name.clone()))
                                        .child(div().w(px(90.)).text_color(t.muted).child(pid.to_string()))
                                        .child(div().w(px(90.)).child(format!("{:.1}", p.cpu)))
                                        .child(div().w(px(110.)).child(bytes(p.mem as f64)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected = Some(pid);
                                            cx.notify();
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1(),
            )
    }

    fn tweaks_page(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let f = self.filter.to_lowercase();
        let dry = self.dry_run;
        let top = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                button(t, "dry", if dry { "Dry run: ON" } else { "Dry run: OFF" })
                    .when(!dry, |b| b.text_color(t.warn))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dry_run = !this.dry_run;
                        cx.notify();
                    })),
            )
            .child(div().text_color(t.muted).child(if dry {
                "Applying only validates and records. Nothing is written."
            } else {
                "Applying asks for root via pkexec, one write per tweak, then reads the value back."
            }))
            .when(self.busy, |d| d.child(badge(t.accent, "working…")));

        let rows = self
            .tweaks
            .iter()
            .zip(&self.current)
            .enumerate()
            .filter(|(_, (tw, _))| {
                f.is_empty()
                    || tw.name.to_lowercase().contains(&f)
                    || tw.description.to_lowercase().contains(&f)
                    || tw.id.contains(&f)
            })
            .map(|(i, (tw, cur))| self.tweak_card(t, i, tw, cur, cx));

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(top)
            .when(self.tweaks.is_empty(), |d| {
                d.child(card(t, "No tweaks").child("No supported kernel controls were found on this system."))
            })
            .children(rows)
            .child(div().text_xs().text_color(t.muted).child(
                "Every tweak here is a runtime kernel setting. Persisting across reboots (sysctl.d, udev rules) is not implemented yet.",
            ))
    }

    fn tweak_card(&self, t: &Theme, i: usize, tw: &Tweak, cur: &Current, cx: &mut Context<Self>) -> AnyElement {
        let choices: Vec<String> = match &tw.values {
            Values::Choices(c) => c.clone(),
            // shortcut: fixed presets for numeric tweaks; add a numeric input when GPUI text input is wired in.
            Values::Range(lo, hi) => [0, 10, 60, 100, 150, 180, 200]
                .into_iter()
                .filter(|v| (lo..=hi).contains(&v))
                .map(|v| v.to_string())
                .collect(),
        };
        let proposed = self.pending.get(&tw.id).cloned();
        let can_apply = !self.busy && proposed.as_deref().is_some_and(|p| p != cur.as_str());
        let (risk_label, risk_color) = match tw.risk {
            Risk::Low => ("Low risk", t.ok),
            Risk::Medium => ("Medium risk", t.warn),
        };
        let yes = |b: bool| if b { "yes" } else { "no" };
        let id = tw.id.clone();

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_lg()
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(tw.name.clone()))
                    .child(badge(risk_color, risk_label))
                    .child(badge(t.muted, format!("{:?}", tw.category)))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(t.muted).child(tw.id.clone())),
            )
            .child(div().text_color(t.muted).child(tw.description))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(t.muted).child("Current:"))
                    .child(badge(t.text, cur.as_str().to_string()))
                    .child(div().pl_3().text_color(t.muted).child("Proposed:"))
                    .children(choices.into_iter().enumerate().map(|(j, c)| {
                        let is_cur = c == cur.as_str();
                        let is_sel = proposed.as_deref() == Some(c.as_str());
                        let (id, val) = (tw.id.clone(), c.clone());
                        button(t, ("choice", i * 64 + j), c)
                            .text_xs()
                            .when(is_cur, |b| b.border_color(t.muted))
                            .when(is_sel, |b| b.bg(t.accent).border_color(t.accent).text_color(t.on_accent))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pending.insert(id.clone(), val.clone());
                                cx.notify();
                            }))
                    })),
            )
            .child(div().child(format!("Benefit: {}", tw.benefit)))
            .child(div().text_color(t.muted).child(format!("Side effects: {}", tw.side_effects)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .text_xs()
                    .text_color(t.muted)
                    .child(format!("Platform: Linux · Root: {} · Reboot: {} · Persists after reboot: {} · Reversible: yes · Files: {}",
                        yes(tw.needs_root), yes(tw.needs_reboot), yes(tw.persists_reboot), tw.targets().len()))
                    .child(div().flex_1())
                    .child(
                        primary(t, ("apply", i), if self.dry_run { "Dry-run apply" } else { "Apply…" })
                            .text_sm()
                            .when(!can_apply, |b| b.opacity(0.4))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(v) = this.pending.get(&id).cloned()
                                    && can_apply
                                {
                                    this.request_apply(id.clone(), v, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn history_page(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.history.iter().enumerate().rev().map(|(i, e)| {
            let (label, color) = match &e.status {
                Status::Applied => ("applied".to_string(), t.ok),
                Status::DryRun => ("dry run".to_string(), t.muted),
                Status::Failed(err) => (format!("failed: {err}"), t.danger),
            };
            let restorable = e.restorable() && self.tweaks.iter().any(|x| x.id == e.tweak_id) && !self.busy;
            let (id, before) = (e.tweak_id.clone(), e.before.clone());
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(t.border)
                .child(
                    div()
                        .w(px(130.))
                        .text_xs()
                        .text_color(t.muted)
                        .child(format!("{} UTC", format_utc(e.unix_secs))),
                )
                .child(div().w(px(220.)).truncate().child(e.tweak_name.clone()))
                .child(div().flex_1().text_color(t.muted).child(format!(
                    "before: {} · requested: {} · after: {}",
                    e.before, e.requested, e.after
                )))
                .child(badge(color, label))
                .when(restorable, |d| {
                    d.child(
                        button(t, ("restore", i), format!("Restore {before}"))
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_apply(id.clone(), before.clone(), cx);
                                cx.notify();
                            })),
                    )
                })
        });
        div()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .when(self.history.is_empty(), |d| {
                d.child(div().p_4().text_color(t.muted).child("No changes recorded yet."))
            })
            .children(rows)
            .child(div().p_3().text_xs().text_color(t.muted).child(format!(
                "Stored at {}. Restores use the current dry-run setting.",
                history::data_dir().map_or("(no data dir)".into(), |d| {
                    d.join("history.jsonl").display().to_string()
                })
            )))
    }
}

impl Render for Ferrum {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::new(self.dark, self.accent);
        let body: AnyElement = match self.page {
            Page::Overview => div()
                .id("scroll")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .child(self.overview(&t))
                .into_any_element(),
            Page::Processes => div().size_full().p_4().child(self.processes(&t, cx)).into_any_element(),
            Page::Tweaks => div()
                .id("scroll")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .child(self.tweaks_page(&t, cx))
                .into_any_element(),
            Page::History => div()
                .id("scroll")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .child(self.history_page(&t, cx))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .bg(t.bg)
            .text_color(t.text)
            .text_sm()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.sidebar(&t, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.header(&t))
                    .children(self.status_bar(&t, cx))
                    .child(div().flex_1().min_h_0().child(body)),
            )
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(ferrum_core::HELPER_FLAG) {
        std::process::exit(ferrum_core::run_helper(&args[1..]));
    }
    let sampler = Sampler::new();
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1180.), px(800.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("Ferrum")),
                    ..Default::default()
                }),
                app_id: Some("ferrum".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Ferrum::new(sampler, window, cx)),
        );
        if let Err(e) = opened {
            eprintln!("ferrum: cannot open window: {e}");
            cx.quit();
        }
        cx.activate(true);
    });
}
