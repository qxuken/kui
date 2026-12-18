#[path = "../../scene.rs"]
mod scene;
use iced::{
    Color, Element, Subscription,
    widget::{Column, Row, Space, container, text},
};
use scene::{Scene, label, shade};

fn view(scene: &Scene) -> Element<'_, ()> {
    let n = scene.tick();
    let mut root = Column::new();
    if let Some(sample) = scene.sample {
        let color = |c: u32| Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8);
        let mut rows: Vec<Element<'_, ()>> = Vec::new();
        sample.rows(n, |height, bg, cells| {
            let mut row = Row::new()
                .height(height as f32)
                .width(600)
                .align_y(iced::Alignment::Center);
            for cell in cells {
                row = if let Some(value) = &cell.text {
                    let mut line = text(value.to_string())
                        .size(cell.size as f32)
                        .width(cell.width as f32)
                        .color(color(cell.color));
                    if sample == scene::samples::Sample::Scripts {
                        line = line.shaping(iced::widget::text::Shaping::Advanced);
                    }
                    row.push(line)
                } else {
                    let fill = color(cell.color);
                    row.push(
                        container(Space::new())
                            .width(cell.width as f32)
                            .height(cell.size as f32)
                            .style(move |_| container::background(fill)),
                    )
                };
            }
            let fill = color(bg);
            rows.push(
                container(row)
                    .padding([0, 20])
                    .style(move |_| container::background(fill))
                    .into(),
            );
        });
        root = Column::with_children(rows);
    } else if scene.grid {
        for y in 0..100 {
            let mut row = Row::new();
            for x in 0..100 {
                let color = Color::from_rgb8(shade(x, y, n), 132, 174);
                row = row.push(
                    container(Space::new())
                        .width(5)
                        .height(5)
                        .style(move |_| container::background(color)),
                );
            }
            root = root.push(row);
        }
    } else {
        for i in 0..25 {
            root = root.push(text(label(i, n)).size(14).height(20));
        }
    }
    scene.mark();
    root.into()
}

fn main() -> iced::Result {
    iced::application(Scene::default, |_: &mut Scene, _: ()| {}, view)
        .subscription(|s| {
            if s.active {
                iced::window::frames().map(|_| ())
            } else {
                Subscription::none()
            }
        })
        .window_size((640., 560.))
        .run()
}
