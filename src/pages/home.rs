use leptos::prelude::*;
use leptos::task::spawn_local;

// might add more, but 3 is a good amount
const FACTS: [(&str, &str, &str, &str); 3] = [
    (
        "What Is Ownership?",
        "Ownership is a set of rules that govern how a Rust program manages memory.",
        "https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html",
        "../../ferris-gesture.png",
    ),
    (
        "Hello, Cargo!",
        "Cargo is Rust’s build system and package manager.",
        "https://doc.rust-lang.org/book/ch01-03-hello-cargo.html",
        "../../cargo.png",
    ),
    (
        "Fearless Concurrency",
        "Handling concurrent programming safely and efficiently is another of Rust’s major goals.",
        "https://doc.rust-lang.org/book/ch16-00-concurrency.html",
        "../../fearlessconcurrency.png",
    ),
];

const STEPS: [(&str, &str); 4] = [
    (
        "Pick an idea",
        "Something you want to exist. Grab one from the list below.",
    ),
    (
        "Build it in Rust",
        "Spend 10 hours on it. Stuck? Ask in the Slack.",
    ),
    (
        "Ship it",
        "Put the code on GitHub and add a demo people can try.",
    ),
    (
        "Open your box",
        "Plushie, stickers and a notebook. Rewrites get a T-shirt too.",
    ),
];

const BUILDS: [(&str, &str, &str); 4] = [
    ("A to-do list you run from the terminal", "cli", "file io"),
    (
        "A Discord bot that posts a quote every morning",
        "bot",
        "async",
    ),
    ("A small game that runs in the browser", "wasm", "game"),
    (
        "An old Python script, rewritten in Rust",
        "rewrite",
        "t-shirt",
    ),
];

// scrolling band under the hero (rendered twice so the loop is seamless).
// unused while the band is commented out in <Home/>.
#[allow(dead_code)]
const TICKER: [&str; 10] = [
    "cargo new",
    "fn main()",
    "let mut x",
    "&borrowed",
    "Option<T>",
    "Result<T, E>",
    ".unwrap()",
    "match",
    "impl Trait",
    "async fn",
];

const SNIPPETS: [(&str, &str); 3] = [
    ("Say hello", "fn main() {\n    println!(\"Hello from Rust!\");\n}\n"),
    ("Count to five", "fn main() {\n    for i in 1..=5 {\n        println!(\"{}\", i);\n    }\n}\n"),
    ("Pick a branch", "fn main() {\n    let n = 3;\n    match n {\n        1 => println!(\"one\"),\n        _ => println!(\"something else\"),\n    }\n}\n"),
];

// ───────────── 2. small building blocks ─────────────

/// Class that makes a card fade in on scroll. Put "still" in `look` to opt out.
fn reveal(look: &str) -> &'static str {
    if look.split_whitespace().any(|c| c == "still") {
        ""
    } else {
        "rv rv-pop"
    }
}

/// Illustration card (Ferris etc): tinted paper, slight tilt, optional caption.
#[component]
fn Pic(
    src: &'static str,
    alt: &'static str,
    #[prop(optional)] cap: &'static str,
    #[prop(optional)] look: &'static str,
) -> impl IntoView {
    view! {
        <figure class=format!("pic {look} {}", reveal(look))>
            <img src=src alt=alt />
            {(!cap.is_empty()).then(|| view! { <figcaption>{cap}</figcaption> })}
        </figure>
    }
}

/// Photo card: image on top, caption strip underneath.
#[component]
fn Photo(
    src: &'static str,
    alt: &'static str,
    #[prop(optional)] cap: &'static str,
    #[prop(optional)] look: &'static str,
) -> impl IntoView {
    view! {
        <figure class=format!("photo {look} {}", reveal(look))>
            <img src=src alt=alt loading="lazy" />
            {(!cap.is_empty()).then(|| view! { <figcaption>{cap}</figcaption> })}
        </figure>
    }
}

// ───────────── 3. code demo ─────────────

// keywords
const KW: &[&str] = &[
    "fn", "let", "mut", "for", "in", "if", "else", "match", "loop", "while", "return", "use",
    "struct", "impl", "pub", "as", "const",
];
// types
const TY: &[&str] = &["u8", "u32", "u64", "i32", "i64", "usize", "bool", "str"];

/// One token class per character: 0 plain, 1 keyword, 2 string, 3 comment,
/// 4 number, 5 function/macro, 6 type.
fn kinds(line: &str) -> Vec<u8> {
    let c: Vec<char> = line.chars().collect();
    let mut k = vec![0u8; c.len()];
    let mut i = 0;

    while i < c.len() {
        let s = i;

        let kind = if c[i] == '/' && c.get(i + 1) == Some(&'/') {
            i = c.len();
            3
        } else if c[i] == '"' {
            i += 1;

            while i < c.len() && c[i] != '"' {
                i += if c[i] == '\\' { 2 } else { 1 };
            }

            i = (i + 1).min(c.len());

            2
        } else if c[i].is_ascii_digit() {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }

            4
        } else if c[i].is_alphabetic() || c[i] == '_' {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }

            let w: String = c[s..i].iter().collect();
            if c.get(i) == Some(&'!') {
                i += 1;
                5
            } else if KW.contains(&w.as_str()) {
                1
            } else if TY.contains(&w.as_str()) || c[s].is_uppercase() {
                6
            } else if c.get(i) == Some(&'(') {
                5
            } else {
                0
            }
        } else {
            i += 1;

            0
        };

        for x in &mut k[s..i.min(c.len())] {
            *x = kind;
        }
    }

    k
}

fn hl_view(code: String) -> impl IntoView {
    code.split('\n')
        .map(|line| {
            let ks = kinds(line);
            let mut parts: Vec<(u8, String)> = vec![];

            for (i, c) in line.chars().enumerate() {
                match parts.last_mut() {
                    Some((k, s)) if *k == ks[i] => s.push(c),
                    _ => parts.push((ks[i], c.to_string())),
                }
            }

            let spans = parts
                .into_iter()
                .map(|(k, s)| view! { <span class=format!("t{k}")>{s}</span> })
                .collect_view();

            view! { <div class="ln">{spans}</div> }
        })
        .collect_view()
}

// The request only runs in the browser. During server rendering the stub
// below is compiled instead, so gloo-net never touches the server build.
#[cfg(feature = "hydrate")]
async fn run_rust(code: &str) -> Result<String, String> {
    use gloo_net::http::Request;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize)]
    struct Req<'a> {
        channel: &'a str,
        mode: &'a str,
        edition: &'a str,
        #[serde(rename = "crateType")]
        crate_type: &'a str,
        tests: bool,
        code: &'a str,
        backtrace: bool,
    }

    #[derive(Deserialize)]
    struct Res {
        success: bool,
        stdout: String,
        stderr: String,
    }

    let body = Req {
        channel: "stable",
        mode: "debug",
        edition: "2021",
        crate_type: "bin",
        tests: false,
        code,
        backtrace: false,
    };

    let res: Res = Request::post("https://play.rust-lang.org/execute")
        .json(&body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| format!("Couldn’t reach the Rust Playground: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    if res.success {
        Ok(res.stdout)
    } else {
        Err(res.stderr)
    }
}

#[cfg(not(feature = "hydrate"))]
async fn run_rust(_code: &str) -> Result<String, String> {
    Err("Running code only works in the browser.".to_string())
}

#[component]
fn Demo() -> impl IntoView {
    let idx = RwSignal::new(0usize);
    let out = RwSignal::new(String::new());
    let state = RwSignal::new("idle");

    let run = move |_| {
        if state.get_untracked() == "running" {
            return;
        }

        state.set("running");
        out.set(String::new());

        let src = SNIPPETS[idx.get_untracked()].1;

        spawn_local(async move {
            match run_rust(src).await {
                Ok(o) => {
                    out.set(o);
                    state.set("done");
                }
                Err(e) => {
                    out.set(e);
                    state.set("error");
                }
            }
        });
    };

    let another = move |_| {
        idx.update(|i| *i = (*i + 1) % SNIPPETS.len());
        out.set(String::new());
        state.set("idle");
    };

    view! {
        <div class="demo">
            <div class="win rv">
                <div class="tab">"main.rs"</div>

                // data-lenis-prevent: wheel scrolling stays inside the editor
                <div class="ed" data-lenis-prevent="">
                    <div class="stack">
                        <div class="hl">{move || hl_view(SNIPPETS[idx.get()].1.to_string())}</div>
                    </div>
                </div>
            </div>

            <div class="demo-side rv">
                <div class="demo-head">
                    <div>
                        <p class="k">"Run this program"</p>
                        <h3>{move || SNIPPETS[idx.get()].0}</h3>
                    </div>

                    // ferris reacts to what the compiler says :yay:
                    // <figure class="pic sm tilt-r c3">
                    //     <img
                    //         src=move || match state.get() {
                    //             "error" => "../../ferrispanic.png",
                    //             "running" => "../../ferris-gesture.png",
                    //             _ => "../../ferris-happy.png",
                    //         }
                    //         alt="Ferris"
                    //     />
                    // </figure>
                </div>

                <div class="row">
                    <button class="btn primary" on:click=run disabled=move || state.get() == "running">
                        {move || if state.get() == "running" { "Running…" } else { "Run" }}
                    </button>
                    <button class="btn" on:click=another>"Try another"</button>
                </div>

                <p class="k">{move || format!("Output ({})", state.get())}</p>
                <pre
                    class=move || if state.get() == "error" { "console err" } else { "console" }
                    data-lenis-prevent=""
                >
                    {move || out.get()}
                </pre>
            </div>
        </div>
    }
}

// ───────────── 4. page sections ─────────────

#[component]
fn Nav() -> impl IntoView {
    view! {
        <nav class="top">
            // the flag
            <a class="flag-link" href="https://hackclub.com">
                <img class="flag" src="/flag-orpheus-top.svg" alt="Hack Club" />
            </a>

            <div class="nav-left"> // haha navbar -- barnav!!
                <img class="nav-ferris" width="120" src="/animated-ferris-new.gif" alt="Animated Ferris banner" />
            </div>

            <div class="nav-right">
                <a href="#faq">"FAQ"</a>
                <a href="https://hackclub.com/slack/">"Join the Slack"</a>
            </div>
        </nav>
    }
}

// hero, program purpose + FERRIS OMG
// (everything here animates in on load with pure CSS: class "rise", delay from --i)
#[component]
fn Hero() -> impl IntoView {
    view! {
        <section class="hero">
            <div class="hero-desc">
                <p class="eyebrow rise" style="--i:0"><b>"Oxidize"</b><span>"a Hack Club YSWS"</span></p>
                <h1>
                    <span class="w rise" style="--i:1">"Learn"</span>" "
                    <span class="w rise" style="--i:2">"Rust,"</span>" "
                    <span class="w rise" style="--i:3">"ship"</span>" "
                    <span class="w rise" style="--i:4">"a"</span>" "
                    <span class="w rise" style="--i:5">"Rust"</span>" "
                    <span class="w rise" style="--i:6">"project"</span>
                    <br />
                    <span class="w rise" style="--i:7">"get"</span>" "
                    <span class="w rise" style="--i:8">"a"</span>" "
                    <span class="w rise" style="--i:9">"free"</span>" "
                    <span class="w rise" style="--i:10">"plushie!"</span>
                </h1>
                <p class="lede rise" style="--i:11">
                    "Spend 10 hours building something in Rust and we’ll ship you a Ferris plushie, Rust stickers and a customized notebook. Rewrite an existing project into Rust and you get a T-shirt too."
                </p>

                <div class="row rise" style="--i:12">
                    <a class="btn primary" href="https://hackclub.com/slack/">"Join the Slack"</a>
                    <a class="btn ghost" href="#faq">"Read the FAQ"</a>
                </div>
            </div>

            <div class="hero-img rise" style="--i:4">
                <Pic
                    src="../../wasm-ferris.png"
                    alt="Ferris the Rust crab wearing a yellow hard hat"
                    cap="hard hat required"
                    look="big tilt-r c1"
                />
                <span class="tag a">"cargo"</span>
                <span class="tag b">"rustc"</span>

                // <Photo
                //     src="../../public/macondo-group-pic.jpg"
                //     alt="A group of friends attending Macondo, in Bogota Colombia"
                //     cap="the crew"
                //     look="mini tilt-l2"
                // />
            </div>
        </section>
    }
}

// you ship / we ship
#[component]
fn Trade() -> impl IntoView {
    view! {
        <section>
            // <Photo
            //     src="../../ferris-together.jpeg"
            //     alt="A Ferris plushie with a friend!"
            //     cap="friends"
            //     look="float-l tilt-l2"
            // />
            <div class="trade">
                <div class="you rv">
                    <p class="k">"You ship"</p>
                    <p class="stat"><b>"10"</b><span>"hours of Rust"</span></p>

                    <h3>"A project you built yourself."</h3>

                    <p class="mu">"A command line tool, a game, a bot, or anything else you can write in Rust."</p>
                </div>

                <div class="arrow" aria-hidden="true"></div>

                <div class="we rv">
                    <p class="k">"We ship"</p>
                    <h3>"A box with Rust goodies in it!!"</h3>

                    <div class="items">
                        <Pic src="../../plushie.jpg" alt="Ferris plushie" cap="Ferris plushie" look="tilt-l c1" />
                        <Pic src="../../stickers.png" alt="Rust stickers" cap="Rust stickers" look="tilt-r c2" />
                        <Pic src="../../notebook-transparent.jpeg" alt="Customized notebook" cap="Notebook" look="tilt-l c3" />
                        <Pic src="../../tshirt-transparent.jpg" alt="T-shirt" cap="T-shirt" look="tilt-r c4 bonus" />
                    </div>

                    <p class="mu">"Designs are subject to change."</p>
                </div>
            </div>
        </section>
    }
}

#[component]
fn HowItWorks() -> impl IntoView {
    view! {
        <section>
            <h2 class="rv">"How it works"</h2>
            <ol class="steps">
                {STEPS
                    .iter()
                    .enumerate()
                    .map(|(i, (t, d))| {
                        view! {
                            <li class="rv">
                                <span class="n">{i + 1}</span>
                                <h3>{*t}</h3>
                                <p class="mu">{*d}</p>
                            </li>
                        }
                    })
                    .collect_view()}
            </ol>
        </section>
    }
}

// live demo
#[component]
fn TryRust() -> impl IntoView {
    view! {
        <section>
            <h2 class="rv">"Try Rust without installing anything"</h2>
            <p class="mu rv">"Pick a program and press Run. It gets compiled by the real Rust compiler on the Rust Playground."</p>
            <Demo />
        </section>
    }
}

// what's rust
#[component]
fn WhatIsRust() -> impl IntoView {
    view! {
        <section class="what">
            <div class="what-head">
                <img src="../../does-not-compute-transparent.png"
                alt="Ferris looking confused"
                cap="this code does not compile!"
                />

                <div class="rv">
                    <h2>"What’s Rust?"</h2>
                    <blockquote class="big">"The Rust programming language helps you write faster, more reliable software."</blockquote>
                    <a class="src" href="https://doc.rust-lang.org/book/ch00-00-introduction.html" target="_blank" rel="noopener">
                        "The Rust Book: Introduction"
                    </a>
                </div>
            </div>
            <div class="facts">
                {FACTS
                    .iter()
                    .enumerate()
                    .map(|(i, (title, quote, url, img))| {
                        let look = ["still tilt-l c1", "still tilt-r c4", "still tilt-l c3"][i];
                        view! {
                            <article class="fact rv">
                                <Pic src=*img alt="" look=look />
                                <h3>{*title}</h3>
                                <blockquote>{*quote}</blockquote>
                                <a href=*url target="_blank" rel="noopener">"Read the chapter"</a>
                            </article>
                        }
                    })
                    .collect_view()}
            </div>
        </section>
    }
}

// photo wall
#[component]
fn Wall() -> impl IntoView {
    view! {
        <section class="wall">
            <div class="wall-head rv">
                <h2>"Build it with friends"</h2>
                <p class="mu">"Hack nights, pair debugging and the occasional snack break."</p>
            </div>
            <div class="wall-grid">
                <Photo src="/img/photos/hack-night.jpg" alt="People hacking around a long table" cap="hack night" look="w1 tilt-l" />
                <Photo src="../../fallout.jpg" alt="Two friends debugging on one laptop" cap="hackclubbers collaborating at fallout" look="w2 tilt-r2" />
                <Photo src="/img/photos/snack-break.jpg" alt="Snacks on a table between laptops" cap="snack break" look="w3 tilt-l2" />
                <Photo src="/img/photos/demo-time.jpg" alt="Someone showing their project to the group" cap="demo time" look="w4 tilt-r" />
                <Photo src="/img/photos/whiteboard.jpg" alt="A whiteboard covered in diagrams" cap="whiteboard session" look="w5 tilt-l" />
            </div>
        </section>
    }
}

// ideas
#[component]
fn Ideas() -> impl IntoView {
    view! {
        <section>
            <div class="sec-head">
                <div class="rv">
                    <h2>"Stuff you could build"</h2>
                    <p class="mu">"Not sure what to make? Start here."</p>
                </div>
            </div>
            <ul class="builds">
                {BUILDS
                    .iter()
                    .map(|(t, a, b)| {
                        view! {
                            <li class="rv">
                                <span>{*t}</span>
                                <span class="tags"><span>{*a}</span><span>{*b}</span></span>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
    }
}

// faq (the nav's #faq link jumps here)
#[component]
fn Faq() -> impl IntoView {
    view! {
        <section id="faq">
            <div class="faq-grid">
                <div>
                    <h2 class="rv">"FAQs"</h2>
                    <details class="rv">
                        <summary>"Do I need to know Rust?"</summary>
                        <p>"No. You’ll learn as you build, and the Rust Book is free online."</p>
                    </details>
                    <details class="rv">
                        <summary>"How do I get the T-shirt?"</summary>
                        <p>"Rewrite an existing project into Rust and submit it."</p>
                    </details>
                    <details class="rv">
                        <summary>"Who can join?"</summary>
                        <p>"Like every Hack Club YSWS, it’s for teenagers 18 and under, anywhere in the world."</p>
                    </details>
                    <details class="rv">
                        <summary>"Does the demo run real Rust?"</summary>
                        <p>"Yes. Your code is compiled and run by rustc on the Rust Playground."</p>
                    </details>
                </div>
                // <Photo
                //     src="/img/photos/office-hours.jpg"
                //     alt="Mentors helping a student at a laptop"
                //     cap="questions welcome"
                //     look="side tilt-r"
                // />
            </div>
        </section>
    }
}

// call to action
#[component]
fn Cta() -> impl IntoView {
    view! {
        <section class="cta">
            <div class="banner rv">
                <div>
                    <h2>"Ready to start?"</h2>
                    <p class="mu">"Bring an idea, or take one from the list above."</p>
                    <div class="row">
                        <a class="btn primary" href="https://hackclub.com/slack/">"Join the Slack"</a>
                        <a class="btn ghost" href="#faq">"Read the FAQ"</a>
                    </div>
                </div>
                <Pic src="../../owoferris.svg" alt="Ferris owo" cap="pls ship owo" look="still tilt-r c3" />
            </div>
        </section>
    }
}

#[component]
fn Footer() -> impl IntoView {
    view! {
        <footer class="foot">
            <div class="foot-inner">
                <div class="foot-top">
                    <img
                        class="rv rv-pop"
                        src="../../pov_golang.png"
                        alt="Gophers carrying the almighty ferris and zero the ziguana"
                        width="300"
                    />

                    <div class="cols">
                        <div>
                            <p class="h">"Event"</p>
                            <a href="#faq">"faqs"</a>
                            <a href="https://doc.rust-lang.org/book/" target="_blank" rel="noopener">"the rust book"</a>
                        </div>

                        <div>
                            <p class="h">"Hack Club"</p>
                            <a href="https://hackclub.com">"hackclub.com"</a>
                            <a href="https://hackclub.com/slack/">"slack"</a>
                            <a href="https://github.com/hackclub">"github"</a>
                            <a href="https://hackclub.com/clubs/">"running a club? →"</a>
                        </div>
                    </div>
                </div>

                <div class="foot-bot">
                    <span>"under WTFPL license"</span>
                </div>
            </div>
        </footer>
    }
}

// ───────────── 5. home ─────────────

#[component]
pub fn Home() -> impl IntoView {
    view! {
        // page effects: background, scroll progress, cursor (all driven by /fx.js)
        <div class="fx-bg" aria-hidden="true"><i class="b1"></i><i class="b2"></i></div>
        <div class="progress" aria-hidden="true"><i></i></div>
        <div class="cursor" aria-hidden="true"></div>

        <Nav />

        <main>
            <Hero />

            // scrolling band
            // <div class="ticker" aria-hidden="true">
            //     <div class="ticker-track">
            //         {TICKER
            //             .iter()
            //             .chain(TICKER.iter())
            //             .map(|w| view! { <span>{*w}</span> })
            //             .collect_view()}
            //     </div>
            // </div>

            <Trade />
            <HowItWorks />
            <TryRust />
            <WhatIsRust />
            // <Wall />
            <Ideas />
            <Faq />
            <Cta />
        </main>

        <Footer />
    }
}
