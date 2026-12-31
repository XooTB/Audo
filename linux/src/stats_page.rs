//! How much you listened: three big numbers and a bar for each of the last 30 days.

use crate::app;
use crate::library_page::left;
use crate::text::length;
use adw::prelude::*;
use gtk::glib;

const DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;
const HEIGHT: f64 = 160.0;

pub fn page() -> audo_core::Result<adw::NavigationPage> {
    let now = glib::DateTime::now_local()?;
    let offset = now.utc_offset().as_milliseconds();
    let stats = app().lib.stats(offset)?;
    let today = (now.to_unix() * 1000 + offset).div_euclid(DAY_MS);
    let on = |day: i64| stats.days.get(&day).copied().unwrap_or(0);

    let numbers = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(24).row_spacing(24);
    let numbers = numbers.min_children_per_line(1).max_children_per_line(3).homogeneous(true).build();
    let hours = |ms: u64| if ms < 36_000_000 { format!("{:.1}", ms as f64 / 3_600_000.0) } else { (ms / 3_600_000).to_string() };
    let week = (today - 6..=today).map(on).sum();
    for (number, what) in [
        (hours(week), "hours in the last 7 days"),
        (hours(stats.total_ms), "hours in all"),
        (stats.finished.to_string(), if stats.finished == 1 { "book finished" } else { "books finished" }),
    ] {
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tile.append(&left(&number, &["big-number"]));
        tile.append(&left(what, &["dim"]));
        let tile = gtk::FlowBoxChild::builder().child(&tile).focusable(false).css_classes(["tile"]).build();
        numbers.append(&tile);
    }

    let most = (today - DAYS + 1..=today).map(on).max().unwrap_or(0);
    let bars = gtk::Box::builder().homogeneous(true).height_request(HEIGHT as i32).vexpand(false).css_classes(["days"]).build();
    for day in today - DAYS + 1..=today {
        let date = now.add_days((day - today) as i32)?.format("%-d %B")?;
        let bar = gtk::Box::builder().valign(gtk::Align::End).css_classes(["day"]).margin_start(1).margin_end(1).build();
        // A day with only a minute still shows.
        bar.set_height_request(if on(day) == 0 { 0 } else { (HEIGHT * on(day) as f64 / most as f64).max(2.0) as i32 });
        bar.set_visible(on(day) > 0);
        // The whole column answers to the pointer, not only the thin bar.
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .tooltip_text(format!("{date}: {}", length(on(day))))
            .build();
        column.set_accessible_role(gtk::AccessibleRole::Img);
        column.update_property(&[gtk::accessible::Property::Label(&format!("{date}: {}", length(on(day))))]);
        column.append(&gtk::Box::builder().vexpand(true).build());
        column.append(&bar);
        bars.append(&column);
    }
    let first = left(&now.add_days(1 - DAYS as i32)?.format("%-d %B")?, &["dim"]);
    first.set_hexpand(true);
    let dates = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dates.append(&first);
    dates.append(&left("Today", &["dim"]));

    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10);
    let all = all.margin_start(32).margin_end(32).margin_top(16).margin_bottom(32).build();
    let title = left("Statistics", &["hero"]);
    title.set_margin_bottom(20);
    all.append(&title);
    all.append(&numbers);
    let heading = left("The last 30 days", &["chapter"]);
    heading.set_margin_top(28);
    all.append(&heading);
    all.append(&left(
        &if most == 0 { "Nothing yet".into() } else { format!("Most in a day: {}", length(most)) },
        &["dim", "numbers"],
    ));
    all.append(&bars);
    all.append(&dates);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    let clamp = adw::Clamp::builder().maximum_size(860).child(&all).build();
    view.set_content(Some(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&clamp).build()));
    Ok(adw::NavigationPage::builder().child(&view).title("Statistics").build())
}
