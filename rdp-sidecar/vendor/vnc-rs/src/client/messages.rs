use crate::{PixelFormat, Rect, VncEncoding, VncError};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug)]
pub(super) enum ClientMsg {
    SetPixelFormat(PixelFormat),
    SetEncodings(Vec<VncEncoding>),
    FramebufferUpdateRequest(Rect, u8),
    KeyEvent(u32, bool),
    /// Portage avash : keysym, scancode XT, appui.
    ToucheQemu(u32, u16, bool),
    PointerEvent(u16, u16, u8),
    /// Le texte, et s'il part en UTF-8 (le serveur l'a montré) plutôt qu'en
    /// Latin-1 : voir `crate::presse_papiers`.
    ClientCutText(String, bool),
}

impl ClientMsg {
    pub(super) async fn write<S>(self, writer: &mut S) -> Result<(), VncError>
    where
        S: AsyncWrite + Unpin,
    {
        match self {
            ClientMsg::SetPixelFormat(pf) => {
                // +--------------+--------------+--------------+
                // | No. of bytes | Type [Value] | Description  |
                // +--------------+--------------+--------------+
                // | 1            | U8 [0]       | message-type |
                // | 3            |              | padding      |
                // | 16           | PIXEL_FORMAT | pixel-format |
                // +--------------+--------------+--------------+
                let mut payload = vec![0_u8, 0, 0, 0];
                payload.extend(<PixelFormat as Into<Vec<u8>>>::into(pf));
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::SetEncodings(encodings) => {
                //  +--------------+--------------+---------------------+
                // | No. of bytes | Type [Value] | Description         |
                // +--------------+--------------+---------------------+
                // | 1            | U8 [2]       | message-type        |
                // | 1            |              | padding             |
                // | 2            | U16          | number-of-encodings |
                // +--------------+--------------+---------------------+

                // This is followed by number-of-encodings repetitions of the following:
                // +--------------+--------------+---------------+
                // | No. of bytes | Type [Value] | Description   |
                // +--------------+--------------+---------------+
                // | 4            | S32          | encoding-type |
                // +--------------+--------------+---------------+
                let mut payload = vec![2, 0];
                payload.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
                for e in encodings {
                    payload.write_u32(e.into()).await?;
                }
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::FramebufferUpdateRequest(rect, incremental) => {
                // +--------------+--------------+--------------+
                // | No. of bytes | Type [Value] | Description  |
                // +--------------+--------------+--------------+
                // | 1            | U8 [3]       | message-type |
                // | 1            | U8           | incremental  |
                // | 2            | U16          | x-position   |
                // | 2            | U16          | y-position   |
                // | 2            | U16          | width        |
                // | 2            | U16          | height       |
                // +--------------+--------------+--------------+
                let mut payload = vec![3, incremental];
                payload.extend_from_slice(&rect.x.to_be_bytes());
                payload.extend_from_slice(&rect.y.to_be_bytes());
                payload.extend_from_slice(&rect.width.to_be_bytes());
                payload.extend_from_slice(&rect.height.to_be_bytes());
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::KeyEvent(keycode, down) => {
                // +--------------+--------------+--------------+
                // | No. of bytes | Type [Value] | Description  |
                // +--------------+--------------+--------------+
                // | 1            | U8 [4]       | message-type |
                // | 1            | U8           | down-flag    |
                // | 2            |              | padding      |
                // | 4            | U32          | key          |
                // +--------------+--------------+--------------+
                let mut payload = vec![4, down as u8, 0, 0];
                payload.write_u32(keycode).await?;
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::ToucheQemu(keysym, scancode, down) => {
                // « QEMU Extended Key Event » : 255, sous-type 0, appui (U16),
                // keysym (U32), touche (U32). Une touche étendue (`0xe0xx`) s'y
                // écrit sur un octet, bit de poids fort levé.
                let touche = if scancode >> 8 == 0xe0 {
                    u32::from(scancode & 0x7f) | 0x80
                } else {
                    u32::from(scancode)
                };
                let mut payload = vec![255, 0, 0, down as u8];
                payload.write_u32(keysym).await?;
                payload.write_u32(touche).await?;
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::PointerEvent(x, y, mask) => {
                // +--------------+--------------+--------------+
                // | No. of bytes | Type [Value] | Description  |
                // +--------------+--------------+--------------+
                // | 1            | U8 [5]       | message-type |
                // | 1            | U8           | button-mask  |
                // | 2            | U16          | x-position   |
                // | 2            | U16          | y-position   |
                // +--------------+--------------+--------------+
                let mut payload = vec![5, mask];
                payload.write_u16(x).await?;
                payload.write_u16(y).await?;
                writer.write_all(&payload).await?;
                Ok(())
            }
            ClientMsg::ClientCutText(s, utf8) => {
                //   +--------------+--------------+--------------+
                //   | No. of bytes | Type [Value] | Description  |
                //   +--------------+--------------+--------------+
                //   | 1            | U8 [6]       | message-type |
                //   | 3            |              | padding      |
                //   | 4            | U32          | length       |
                //   | length       | U8 array     | text         |
                //   +--------------+--------------+--------------+
                // Latin-1 (RFC 6143, 7.5.6) tant que le serveur n'a pas montré
                // qu'il parle UTF-8, puis UTF-8 (voir `crate::presse_papiers`).
                // Borné comme le texte reçu : un collage démesuré ne part pas.
                let octets = crate::presse_papiers::encoder_texte_coupe(&s, utf8);
                if octets.len() > crate::codec::TEXTE_MAX {
                    return Err(VncError::General(format!(
                        "texte du presse-papiers de {} octets, plus que la borne de {}",
                        octets.len(),
                        crate::codec::TEXTE_MAX
                    )));
                }
                let mut payload = vec![6_u8, 0, 0, 0];
                payload.write_u32(octets.len() as u32).await?;
                payload.write_all(&octets).await?;
                writer.write_all(&payload).await?;
                Ok(())
            }
        }
    }
}

#[derive(Debug)]
pub(super) enum ServerMsg {
    FramebufferUpdate(u16),
    // SetColorMapEntries,
    Bell,
    /// Les octets bruts : leur codage se décide dans `crate::presse_papiers`.
    ServerCutText(Vec<u8>),
    /// Un texte trop long pour être gardé, et sa longueur : ses octets sont encore
    /// dans le flux, à passer par [`jeter`].
    TexteTropLong(u32),
}

/// Lit et jette `len` octets, par petits morceaux : rien n'est alloué à la mesure
/// de ce qu'annonce le serveur.
pub(super) async fn jeter<S>(reader: &mut S, len: u32) -> Result<(), VncError>
where
    S: AsyncRead + Unpin,
{
    let lus = tokio::io::copy(&mut reader.take(u64::from(len)), &mut tokio::io::sink()).await?;
    if lus < u64::from(len) {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(())
}

impl ServerMsg {
    pub(super) async fn read<S>(reader: &mut S) -> Result<Self, VncError>
    where
        S: AsyncRead + Unpin,
    {
        let server_msg = reader.read_u8().await?;

        match server_msg {
            0 => {
                // FramebufferUpdate
                //   +--------------+--------------+----------------------+
                //   | No. of bytes | Type [Value] | Description          |
                //   +--------------+--------------+----------------------+
                //   | 1            | U8 [0]       | message-type         |
                //   | 1            |              | padding              |
                //   | 2            | U16          | number-of-rectangles |
                //   +--------------+--------------+----------------------+
                let _padding = reader.read_u8().await?;
                let rects = reader.read_u16().await?;
                Ok(ServerMsg::FramebufferUpdate(rects))
            }
            1 => {
                // SetColorMapEntries
                // +--------------+--------------+------------------+
                // | No. of bytes | Type [Value] | Description      |
                // +--------------+--------------+------------------+
                // | 1            | U8 [1]       | message-type     |
                // | 1            |              | padding          |
                // | 2            | U16          | first-color      |
                // | 2            | U16          | number-of-colors |
                // +--------------+--------------+------------------+
                // Le client demande toujours des couleurs vraies : ce
                // message ne devrait jamais venir. Un serveur qui l'envoie
                // quand même ferme la session par une erreur, pas par une
                // panique (`unimplemented!` à l'origine).
                Err(VncError::WrongServerMessage)
            }
            2 => {
                // Bell
                //   +--------------+--------------+--------------+
                //   | No. of bytes | Type [Value] | Description  |
                //   +--------------+--------------+--------------+
                //   | 1            | U8 [2]       | message-type |
                //   +--------------+--------------+--------------+
                Ok(ServerMsg::Bell)
            }
            3 => {
                // ServerCutText
                // +--------------+--------------+--------------+
                // | No. of bytes | Type [Value] | Description  |
                // +--------------+--------------+--------------+
                // | 1            | U8 [3]       | message-type |
                // | 3            |              | padding      |
                // | 4            | U32          | length       |
                // | length       | U8 array     | text         |
                // +--------------+--------------+--------------+
                let mut padding = [0; 3];
                reader.read_exact(&mut padding).await?;
                let len = reader.read_u32().await?;
                // Borne propre au texte : la longueur vient du serveur, et
                // celle des pixels (256 Mio) serait bien trop large pour un
                // presse-papiers. Il suffit de copier là-bas un grand texte pour
                // la dépasser : il est jeté, la session continue. La forme
                // étendue (longueur négative) n'est jamais annoncée par ce
                // client : lue comme une longueur de plus de 2 Gio, elle ferme.
                if len > crate::codec::TEXTE_JETE_MAX {
                    return Err(VncError::General(format!(
                        "le serveur annonce un texte de presse-papiers de {len} octets, plus que la borne de {}",
                        crate::codec::TEXTE_JETE_MAX
                    )));
                }
                if len as usize > crate::codec::TEXTE_MAX {
                    return Ok(Self::TexteTropLong(len));
                }
                let mut buffer_str = crate::codec::tampon_texte(len as usize)?;
                reader.read_exact(&mut buffer_str).await?;
                // Le codage (Latin-1 ou UTF-8) se décide à la lecture de
                // l'événement, qui sait aussi en tenir compte pour l'envoi.
                Ok(Self::ServerCutText(buffer_str))
            }
            _ => Err(VncError::WrongServerMessage),
        }
    }
}
