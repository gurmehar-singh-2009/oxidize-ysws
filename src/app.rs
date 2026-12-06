use leptos::prelude::*;
use leptos_meta::{provide_meta_context, MetaTags, Stylesheet, Title};
use leptos_router::{
    components::{Route, Router, Routes},
    StaticSegment,
};

use crate::pages::dashboard::Dashboard;
use crate::pages::home::Home;
use crate::pages::identity::provide_identity;

pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <AutoReload options=options.clone() />
                <HydrationScripts options/>
                <MetaTags/>

                <script src="/lenis.min.js" defer=true></script>
                <script src="/fx.js" defer=true></script>
                // <script src="/cursor.js" defer=true></script>
            </head>
            <body>
                <App/>
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    // Provides context that manages stylesheets, titles, meta tags, etc.
    provide_meta_context();
    // Dashboard identity (a local stand-in until Hack Club Auth is wired in).
    provide_identity();

    view! {
        // injects a stylesheet into the document <head>
        // id=leptos means cargo-leptos will hot-reload this stylesheet
        <Stylesheet id="leptos" href="/pkg/oxidize.css"/>

        // sets the document title
        <Title text="Oxidize - YSWS"/>

        // content for this welcome page
        <Router>
            // Page-wide effects (background, scroll progress, Ferris cursor).
            // Kept outside <Routes> so they exist on every page, including
            // /dashboard — fx.js needs these nodes to attach to.
            <div class="fx-bg" aria-hidden="true"><i class="b1"></i><i class="b2"></i></div>
            <div class="progress" aria-hidden="true"><i></i></div>
            <div class="cursor" aria-hidden="true"></div>

            <main>
                <Routes fallback=|| "Page not found.".into_view()>
                    <Route path=StaticSegment("") view=Home/>
                    <Route path=StaticSegment("dashboard") view=Dashboard/>
                </Routes>
            </main>
        </Router>
    }
}
