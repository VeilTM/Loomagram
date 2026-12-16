//! WebSocket: на компьютере и телефоне — tungstenite, в браузере — сокет самой страницы.
use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};

pub enum Incoming {
    Text(String),
    Binary(Vec<u8>),
    /// Сервер закрыл соединение, с кодом причины.
    Closed(Option<u16>),
    Other,
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};

    type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
    pub struct Writer(SplitSink<Socket, Message>);
    pub struct Reader(SplitStream<Socket>);

    pub async fn connect(url: &str) -> Option<(Writer, Reader)> {
        let (socket, _) = tokio_tungstenite::connect_async(url).await.ok()?;
        let (write, read) = socket.split();
        Some((Writer(write), Reader(read)))
    }

    impl Writer {
        pub async fn text(&mut self, text: String) -> bool {
            self.0.send(Message::text(text)).await.is_ok()
        }
        pub async fn binary(&mut self, bytes: Vec<u8>) -> bool {
            self.0.send(Message::binary(bytes)).await.is_ok()
        }
        pub async fn close(&mut self) {
            let _ = self.0.close().await;
        }
    }

    impl Reader {
        /// None — связь оборвалась.
        pub async fn next(&mut self) -> Option<Incoming> {
            Some(match self.0.next().await?.ok()? {
                Message::Text(text) => Incoming::Text(text.to_string()),
                Message::Binary(bytes) => Incoming::Binary(bytes.into()),
                Message::Close(close) => Incoming::Closed(close.map(|c| u16::from(c.code))),
                _ => Incoming::Other,
            })
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use gloo_net::websocket::{futures::WebSocket, Message, WebSocketError};

    pub struct Writer(SplitSink<WebSocket, Message>);
    pub struct Reader(SplitStream<WebSocket>);

    pub async fn connect(url: &str) -> Option<(Writer, Reader)> {
        let (write, read) = WebSocket::open(url).ok()?.split();
        Some((Writer(write), Reader(read)))
    }

    impl Writer {
        pub async fn text(&mut self, text: String) -> bool {
            self.0.send(Message::Text(text)).await.is_ok()
        }
        pub async fn binary(&mut self, bytes: Vec<u8>) -> bool {
            self.0.send(Message::Bytes(bytes)).await.is_ok()
        }
        pub async fn close(&mut self) {
            let _ = self.0.close().await;
        }
    }

    impl Reader {
        pub async fn next(&mut self) -> Option<Incoming> {
            Some(match self.0.next().await? {
                Ok(Message::Text(text)) => Incoming::Text(text),
                Ok(Message::Bytes(bytes)) => Incoming::Binary(bytes),
                Err(WebSocketError::ConnectionClose(event)) => Incoming::Closed(Some(event.code)),
                Err(_) => return None,
            })
        }
    }
}

pub use imp::*;
