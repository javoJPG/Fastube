//! El hueco donde se dibuja el vídeo.

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::{Element, Event, Fill, Length, Rectangle, Size, Theme, window};

use crate::app::Message;

/// Ocupa todo el espacio y avisa de dónde ha quedado, para poner ahí el vídeo.
///
/// Vuelve a avisar si cambia `epoch`, aunque siga en el mismo sitio.
pub fn surface<'a>(epoch: u64) -> Element<'a, Message> {
    Element::new(Surface { epoch })
}

struct Surface {
    epoch: u64,
}

#[derive(Default)]
struct Placed(Option<(Rectangle, u64)>);

impl<Renderer: renderer::Renderer> Widget<Message, Theme, Renderer> for Surface {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Fill, Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Placed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Placed::default())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let placed = tree.state.downcast_mut::<Placed>();
            let now = Some((layout.bounds(), self.epoch));
            if placed.0 != now {
                placed.0 = now;
                shell.publish(Message::VideoPlaced(layout.bounds()));
            }
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        _renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }
}
