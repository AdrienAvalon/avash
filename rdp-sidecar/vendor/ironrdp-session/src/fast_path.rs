use std::sync::Arc;

use ironrdp_bulk::BulkCompressor;
use ironrdp_core::{DecodeErrorKind, ReadCursor, WriteBuf, decode_cursor};
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_graphics::pointer::{DecodedPointer, PointerBitmapTarget};
use ironrdp_graphics::rdp6::BitmapStreamDecoder;
use ironrdp_graphics::rle::RlePixelFormat;
use ironrdp_pdu::bitmap::BitmapUpdateData;
use ironrdp_pdu::codecs::rfx::FrameAcknowledgePdu;
use ironrdp_pdu::fast_path::{FastPathHeader, FastPathUpdate, FastPathUpdatePdu, Fragmentation};
use ironrdp_pdu::geometry::{InclusiveRectangle, Rectangle as _};
use ironrdp_pdu::pointer::PointerUpdateData;
use ironrdp_pdu::rdp::capability_sets::{CODEC_ID_NONE, CODEC_ID_REMOTEFX, CodecId};
use ironrdp_pdu::rdp::headers::{CompressionFlags, ShareDataPdu};
use ironrdp_pdu::surface_commands::{FrameAction, FrameMarkerPdu, SurfaceCommand};
use tracing::{debug, trace, warn};

use crate::image::DecodedImage;
use crate::palette::Palette;
use crate::pointer::PointerCache;
use crate::{SessionError, SessionErrorExt as _, SessionResult, custom_err, reason_err, rfx};

#[derive(Debug)]
pub enum UpdateKind {
    None,
    Region(InclusiveRectangle),
    PointerDefault,
    PointerHidden,
    PointerPosition { x: u16, y: u16 },
    PointerBitmap(Arc<DecodedPointer>),
}

pub struct Processor {
    complete_data: CompleteData,
    rfx_handler: rfx::DecodingContext,
    marker_processor: FrameMarkerProcessor,
    bitmap_stream_decoder: BitmapStreamDecoder,
    pointer_cache: PointerCache,
    use_system_pointer: bool,
    mouse_pos_update: Option<(u16, u16)>,
    enable_server_pointer: bool,
    pointer_software_rendering: bool,
    /// Bulk decompressor for server-to-client compressed PDUs.
    /// `None` when compression was not negotiated.
    bulk_decompressor: Option<BulkCompressor>,
    /// Current 8bpp color palette. Updated by Palette fast-path updates.
    palette: Palette,
    #[cfg(feature = "qoiz")]
    zdctx: zstd_safe::DCtx<'static>,
}


/// Retire le remplissage de fin de ligne d'un bitmap décodé.
///
/// RDP autorise `bitmapWidth` à dépasser la largeur du rectangle de destination
/// (MS-RDPBCGR 2.2.9.1.1.3.1.2.2) : xrdp complète ainsi ses tuiles, 340 pixels
/// annoncés pour un rectangle de 337. Les fonctions `apply_*` relisent le
/// tampon en le découpant à la largeur du RECTANGLE ; si le tampon est écrit à
/// celle du BITMAP, chaque ligne glisse de la différence et l'image part en
/// biais. Le chemin non compressé retire déjà ce remplissage ; les chemins
/// compressés, non.
fn retirer_remplissage(buf: &mut Vec<u8>, largeur_bitmap: usize, largeur_rect: usize, hauteur: usize, octets_par_pixel: usize) {
    if largeur_bitmap <= largeur_rect {
        return;
    }
    let ligne = largeur_bitmap * octets_par_pixel;
    let garde = largeur_rect * octets_par_pixel;
    let mut ecrit = 0usize;
    for r in 0..hauteur {
        let debut = r * ligne;
        if debut + garde > buf.len() {
            break;
        }
        buf.copy_within(debut..debut + garde, ecrit);
        ecrit += garde;
    }
    buf.truncate(ecrit);
}

/// Applique un bitmap RLE entrelacé décompressé, selon le format rendu par le
/// décodeur.
///
/// Un seul point de passage, pour que chaque format retire le remplissage, le
/// 8 bits indexé compris.
fn appliquer_bitmap_rle(
    image: &mut DecodedImage,
    buf: &mut Vec<u8>,
    format: RlePixelFormat,
    largeur_bitmap: usize,
    hauteur: usize,
    rectangle: &InclusiveRectangle,
    palette: &[[u8; 3]; 256],
) -> SessionResult<InclusiveRectangle> {
    let largeur_rect = usize::from(rectangle.width());

    let octets_par_pixel = match format {
        RlePixelFormat::Rgb8 => 1,
        RlePixelFormat::Rgb15 | RlePixelFormat::Rgb16 => 2,
        RlePixelFormat::Rgb24 => 3,
    };
    retirer_remplissage(buf, largeur_bitmap, largeur_rect, hauteur, octets_par_pixel);

    match format {
        RlePixelFormat::Rgb16 => image.apply_rgb16_bitmap(buf, rectangle),
        RlePixelFormat::Rgb15 => image.apply_rgb15_bitmap(buf, rectangle),
        RlePixelFormat::Rgb24 => image.apply_bgr24_bitmap(buf, rectangle),
        RlePixelFormat::Rgb8 => image.apply_rgb8_with_palette(buf, rectangle, palette),
    }
}

impl Processor {
    pub fn update_mouse_pos(&mut self, x: u16, y: u16) {
        self.mouse_pos_update = Some((x, y));
    }

    /// Process input fast path frame and return list of updates.
    pub fn process(
        &mut self,
        image: &mut DecodedImage,
        input: &[u8],
        output: &mut WriteBuf,
    ) -> SessionResult<Vec<UpdateKind>> {
        let mut processor_updates = Vec::new();

        if let Some((x, y)) = self.mouse_pos_update.take() {
            if let Some(rect) = image.move_pointer(x, y)? {
                processor_updates.push(UpdateKind::Region(rect));
            }
        }

        let mut input = ReadCursor::new(input);

        let header = decode_cursor::<FastPathHeader>(&mut input).map_err(SessionError::decode)?;
        trace!(fast_path_header = ?header, "Received Fast-Path packet");

        // A single FastPath output PDU can contain multiple updates.
        // Loop over all updates within the PDU payload.
        while !input.is_empty() {
            let update_result = self.process_single_update(&mut input, image, output)?;
            processor_updates.extend(update_result);
        }

        Ok(processor_updates)
    }

    /// Process a single FastPath update from the cursor, advancing past it.
    fn process_single_update(
        &mut self,
        input: &mut ReadCursor<'_>,
        image: &mut DecodedImage,
        output: &mut WriteBuf,
    ) -> SessionResult<Vec<UpdateKind>> {
        let mut processor_updates = Vec::new();

        let update_pdu = decode_cursor::<FastPathUpdatePdu<'_>>(input).map_err(SessionError::decode)?;
        trace!(fast_path_update_fragmentation = ?update_pdu.fragmentation);

        // Decompress the payload if the server sent it compressed.
        let decompressed_data;
        let payload = if let Some(flags) = update_pdu.compression_flags {
            if flags.contains(CompressionFlags::COMPRESSED) || flags.contains(CompressionFlags::FLUSHED) {
                let bulk_flags =
                    u32::from(flags.bits()) | u32::from(update_pdu.compression_type.map_or(0, |ct| ct.as_u8()));

                if let Some(ref mut decompressor) = self.bulk_decompressor {
                    let decompressed = decompressor
                        .decompress(update_pdu.data, bulk_flags)
                        .map_err(|e| reason_err!("FastPath", "bulk decompression failed: {}", e))?;
                    // Copy decompressed data before accessing metrics (releases the mutable borrow).
                    decompressed_data = decompressed.to_vec();
                    debug!(
                        compressed_size = update_pdu.data.len(),
                        decompressed_size = decompressed_data.len(),
                        compression_type = ?update_pdu.compression_type,
                        compression_ratio = format_args!("{:.2}x", decompressor.compression_ratio()),
                        total_compressed = decompressor.total_compressed_bytes(),
                        total_uncompressed = decompressor.total_uncompressed_bytes(),
                        "Decompressed FastPath update"
                    );
                    decompressed_data.as_slice()
                } else {
                    warn!("Received compressed FastPath data but no decompressor is configured");
                    update_pdu.data
                }
            } else {
                // Compression flags present but COMPRESSED bit not set — pass data through.
                // Still need to inform the decompressor of FLUSHED/AT_FRONT flags even
                // without compressed payload.
                update_pdu.data
            }
        } else {
            update_pdu.data
        };

        let processed_complete_data = self.complete_data.process_data(payload, update_pdu.fragmentation)?;

        let update_code = update_pdu.update_code;

        let Some(data) = processed_complete_data else {
            return Ok(processor_updates);
        };

        let update = FastPathUpdate::decode_with_code(data.as_slice(), update_code);

        match update {
            Ok(FastPathUpdate::SurfaceCommands(surface_commands)) => {
                trace!("Received Surface Commands: {} pieces", surface_commands.len());
                let update_region = self.process_surface_commands(image, output, surface_commands)?;
                processor_updates.push(UpdateKind::Region(update_region));
            }
            Ok(FastPathUpdate::Bitmap(bitmap_update)) => {
                trace!("Received bitmap update");
                let updates = self.process_bitmap_update(image, bitmap_update)?;
                processor_updates.extend(updates);
            }
            Ok(FastPathUpdate::Pointer(update)) => {
                let updates = self.process_pointer_update(image, update)?;
                processor_updates.extend(updates);
            }
            Ok(FastPathUpdate::Palette(palette_data)) => {
                trace!("Received palette update");
                self.palette.process_update(palette_data);
            }
            Err(e) => {
                // FIXME: This seems to be a way of special-handling the error case in FastPathUpdate::decode_cursor_with_code
                // to ignore the unsupported update PDUs, but this is a fragile logic and the rationale behind it is not
                // obvious.
                if let DecodeErrorKind::InvalidField { field, reason } = e.kind() {
                    warn!(field, reason, "Received invalid Fast-Path update");
                    processor_updates.push(UpdateKind::None);
                } else {
                    return Err(custom_err!("Fast-Path", e));
                }
            }
        };

        Ok(processor_updates)
    }

    /// Process a bitmap update, shared between fast-path and slow-path pipelines.
    pub fn process_bitmap_update(
        &mut self,
        image: &mut DecodedImage,
        bitmap_update: BitmapUpdateData<'_>,
    ) -> SessionResult<Vec<UpdateKind>> {
        let mut buf = Vec::new();
        let mut update_kind = UpdateKind::None;

        for update in bitmap_update.rectangles {
            trace!("{update:?}");
            // Écarter tout de suite les rectangles dégénérés : plus bas, la
            // largeur et la hauteur sont calculées par soustraction, sans
            // vérifier l'ordre des bords (trouvé par fuzzing).
            if update.rectangle.right < update.rectangle.left
                || update.rectangle.bottom < update.rectangle.top
            {
                warn!("rectangle dégénéré ignoré : {:?}", update.rectangle);
                continue;
            }
            buf.clear();

            // Bitmap data is either compressed or uncompressed, depending
            // on whether the BITMAP_COMPRESSION flag is present in the
            // flags field.
            let update_rectangle = if update
                .compression_flags
                .contains(ironrdp_pdu::bitmap::Compression::BITMAP_COMPRESSION)
            {
                if update.bits_per_pixel == 32 {
                    // Compressed bitmaps at a color depth of 32 bpp are compressed using RDP 6.0
                    // Bitmap Compression and stored inside an RDP 6.0 Bitmap Compressed Stream
                    // structure ([MS-RDPEGDI] section 2.2.2.5.1).
                    debug!("32 bpp compressed RDP6_BITMAP_STREAM");

                    match self.bitmap_stream_decoder.decode_bitmap_stream_to_rgb24(
                        update.bitmap_data,
                        &mut buf,
                        usize::from(update.width),
                        usize::from(update.height),
                    ) {
                        Ok(()) => {
                            retirer_remplissage(
                                &mut buf,
                                usize::from(update.width),
                                usize::from(update.rectangle.width()),
                                usize::from(update.height),
                                3,
                            );
                            image.apply_rgb24(&buf, &update.rectangle, true)?
                        }
                        Err(err) => {
                            warn!("Invalid RDP6_BITMAP_STREAM: {err}");
                            update.rectangle.clone()
                        }
                    }
                } else {
                    // Compressed bitmaps not in 32 bpp format are compressed using Interleaved
                    // RLE and encapsulated in an RLE Compressed Bitmap Stream structure (section
                    // 2.2.9.1.1.3.1.2.4).
                    debug!(bpp = update.bits_per_pixel, "Non-32 bpp compressed RLE_BITMAP_STREAM",);

                    match ironrdp_graphics::rle::decompress(
                        update.bitmap_data,
                        &mut buf,
                        usize::from(update.width),
                        usize::from(update.height),
                        usize::from(update.bits_per_pixel),
                    ) {
                        Ok(format) => appliquer_bitmap_rle(
                            image,
                            &mut buf,
                            format,
                            usize::from(update.width),
                            usize::from(update.height),
                            &update.rectangle,
                            self.palette.colors(),
                        )?,

                        Err(e) => {
                            warn!("Invalid RLE-compressed bitmap: {e}");
                            update.rectangle.clone()
                        }
                    }
                }
            } else {
                // Uncompressed bitmap data is formatted as a bottom-up, left-to-right series of
                // pixels. Each pixel is a whole number of bytes. Each row contains a multiple of
                // four bytes (including up to three bytes of padding, as necessary).
                // [MS-RDPBCGR] 2.2.9.1.1.3.1.2.2
                trace!("Uncompressed raw bitmap");

                let bpp = usize::from(update.bits_per_pixel);
                let width = usize::from(update.width);
                let bytes_per_pixel = bpp.div_ceil(8);
                let row_bytes = width * bytes_per_pixel;
                let padded_row_bytes = (row_bytes + 3) & !3;

                if padded_row_bytes != row_bytes {
                    // Strip per-row padding before passing to the bitmap apply functions,
                    // which expect tightly packed pixel data.
                    buf.clear();
                    for row in update.bitmap_data.chunks(padded_row_bytes) {
                        let end = row_bytes.min(row.len());
                        buf.extend_from_slice(&row[..end]);
                    }

                    match update.bits_per_pixel {
                        8 => image.apply_rgb8_with_palette(&buf, &update.rectangle, self.palette.colors())?,
                        15 => image.apply_rgb15_bitmap(&buf, &update.rectangle)?,
                        16 => image.apply_rgb16_bitmap(&buf, &update.rectangle)?,
                        24 => image.apply_bgr24_bitmap(&buf, &update.rectangle)?,
                        32 => image.apply_rgb32_bitmap(&buf, PixelFormat::BgrX32, &update.rectangle)?,
                        _ => {
                            warn!("Unsupported uncompressed bitmap depth: {bpp} bpp");
                            update.rectangle.clone()
                        }
                    }
                } else {
                    match update.bits_per_pixel {
                        8 => image.apply_rgb8_with_palette(
                            update.bitmap_data,
                            &update.rectangle,
                            self.palette.colors(),
                        )?,
                        15 => image.apply_rgb15_bitmap(update.bitmap_data, &update.rectangle)?,
                        16 => image.apply_rgb16_bitmap(update.bitmap_data, &update.rectangle)?,
                        24 => image.apply_bgr24_bitmap(update.bitmap_data, &update.rectangle)?,
                        32 => image.apply_rgb32_bitmap(update.bitmap_data, PixelFormat::BgrX32, &update.rectangle)?,
                        _ => {
                            warn!("Unsupported uncompressed bitmap depth: {bpp} bpp");
                            update.rectangle.clone()
                        }
                    }
                }
            };

            match update_kind {
                UpdateKind::Region(current) => update_kind = UpdateKind::Region(current.union(&update_rectangle)),
                _ => update_kind = UpdateKind::Region(update_rectangle),
            }
        }

        Ok(vec![update_kind])
    }

    /// Process a pointer update, shared between fast-path and slow-path pipelines.
    pub fn process_pointer_update(
        &mut self,
        image: &mut DecodedImage,
        update: PointerUpdateData<'_>,
    ) -> SessionResult<Vec<UpdateKind>> {
        let mut processor_updates = Vec::new();

        if !self.enable_server_pointer {
            return Ok(processor_updates);
        }

        let bitmap_target = if self.pointer_software_rendering {
            PointerBitmapTarget::Software
        } else {
            PointerBitmapTarget::Accelerated
        };

        match update {
            PointerUpdateData::SetHidden => {
                processor_updates.push(UpdateKind::PointerHidden);
                if self.pointer_software_rendering && !self.use_system_pointer {
                    self.use_system_pointer = true;
                    if let Some(rect) = image.hide_pointer()? {
                        processor_updates.push(UpdateKind::Region(rect));
                    }
                }
            }
            PointerUpdateData::SetDefault => {
                processor_updates.push(UpdateKind::PointerDefault);
                if self.pointer_software_rendering && !self.use_system_pointer {
                    self.use_system_pointer = true;
                    if let Some(rect) = image.hide_pointer()? {
                        processor_updates.push(UpdateKind::Region(rect));
                    }
                }
            }
            PointerUpdateData::SetPosition(position) => {
                if self.use_system_pointer || !self.pointer_software_rendering {
                    processor_updates.push(UpdateKind::PointerPosition {
                        x: position.x,
                        y: position.y,
                    });
                } else if let Some(rect) = image.move_pointer(position.x, position.y)? {
                    processor_updates.push(UpdateKind::Region(rect));
                }
            }
            PointerUpdateData::Color(pointer) => {
                let cache_index = pointer.cache_index;

                let decoded_pointer = Arc::new(
                    DecodedPointer::decode_color_pointer_attribute(&pointer, bitmap_target)
                        .map_err(|e| SessionError::custom("failed to decode color pointer attribute", e))?,
                );

                let _ = self
                    .pointer_cache
                    .insert(usize::from(cache_index), Arc::clone(&decoded_pointer));

                if !self.pointer_software_rendering {
                    processor_updates.push(UpdateKind::PointerBitmap(Arc::clone(&decoded_pointer)));
                } else if let Some(rect) = image.update_pointer(decoded_pointer)? {
                    processor_updates.push(UpdateKind::Region(rect));
                }
            }
            PointerUpdateData::Cached(cached) => {
                let cache_index = cached.cache_index;

                if let Some(cached_pointer) = self.pointer_cache.get(usize::from(cache_index)) {
                    // Disable system pointer
                    processor_updates.push(UpdateKind::PointerHidden);
                    self.use_system_pointer = false;
                    // Send graphics update
                    if !self.pointer_software_rendering {
                        processor_updates.push(UpdateKind::PointerBitmap(Arc::clone(&cached_pointer)));
                    } else if let Some(rect) = image.update_pointer(cached_pointer)? {
                        processor_updates.push(UpdateKind::Region(rect));
                    } else {
                        // In case pointer was hidden previously
                        if let Some(rect) = image.show_pointer()? {
                            processor_updates.push(UpdateKind::Region(rect));
                        }
                    }
                } else {
                    warn!("Cached pointer not found {}", cache_index);
                }
            }
            PointerUpdateData::New(pointer) => {
                let cache_index = pointer.color_pointer.cache_index;

                let decoded_pointer = Arc::new(
                    DecodedPointer::decode_pointer_attribute(&pointer, bitmap_target)
                        .map_err(|e| SessionError::custom("failed to decode pointer attribute", e))?,
                );

                let _ = self
                    .pointer_cache
                    .insert(usize::from(cache_index), Arc::clone(&decoded_pointer));

                if !self.pointer_software_rendering {
                    processor_updates.push(UpdateKind::PointerBitmap(Arc::clone(&decoded_pointer)));
                } else if let Some(rect) = image.update_pointer(decoded_pointer)? {
                    processor_updates.push(UpdateKind::Region(rect));
                }
            }
            PointerUpdateData::Large(pointer) => {
                let cache_index = pointer.cache_index;

                let decoded_pointer: Arc<DecodedPointer> = Arc::new(
                    DecodedPointer::decode_large_pointer_attribute(&pointer, bitmap_target)
                        .map_err(|e| SessionError::custom("failed to decode large pointer attribute", e))?,
                );

                let _ = self
                    .pointer_cache
                    .insert(usize::from(cache_index), Arc::clone(&decoded_pointer));

                if !self.pointer_software_rendering {
                    processor_updates.push(UpdateKind::PointerBitmap(Arc::clone(&decoded_pointer)));
                } else if let Some(rect) = image.update_pointer(decoded_pointer)? {
                    processor_updates.push(UpdateKind::Region(rect));
                }
            }
        };

        Ok(processor_updates)
    }

    fn process_surface_commands(
        &mut self,
        image: &mut DecodedImage,
        output: &mut WriteBuf,
        surface_commands: Vec<SurfaceCommand<'_>>,
    ) -> SessionResult<InclusiveRectangle> {
        let mut update_rectangle = None;

        for command in surface_commands {
            match command {
                SurfaceCommand::SetSurfaceBits(bits) | SurfaceCommand::StreamSurfaceBits(bits) => {
                    let codec_id = CodecId::from_u8(bits.extended_bitmap_data.codec_id).ok_or_else(|| {
                        reason_err!(
                            "Fast-Path",
                            "unexpected codec ID: {:x}",
                            bits.extended_bitmap_data.codec_id
                        )
                    })?;

                    trace!(?codec_id, "Surface bits");

                    let destination = bits.destination;
                    // TODO(@pacmancoder): Correct rectangle conversion logic should
                    // be revisited when `rectangle_processing.rs` from
                    // `ironrdp-graphics` will be refactored to use generic `Rectangle`
                    // trait instead of hardcoded `InclusiveRectangle`.
                    let destination = InclusiveRectangle {
                        left: destination.left,
                        top: destination.top,
                        right: destination.right - 1,
                        bottom: destination.bottom - 1,
                    };
                    match codec_id {
                        CODEC_ID_NONE => {
                            let ext_data = bits.extended_bitmap_data;
                            let rectangle = match ext_data.bpp {
                                8 => {
                                    image.apply_rgb8_with_palette(ext_data.data, &destination, self.palette.colors())?
                                }
                                15 => image.apply_rgb15_bitmap(ext_data.data, &destination)?,
                                16 => image.apply_rgb16_bitmap(ext_data.data, &destination)?,
                                24 => image.apply_bgr24_bitmap(ext_data.data, &destination)?,
                                32 => image.apply_rgb32_bitmap(ext_data.data, PixelFormat::BgrX32, &destination)?,
                                bpp => {
                                    warn!("Unsupported surface CODEC_ID_NONE bpp: {bpp}");
                                    continue;
                                }
                            };
                            update_rectangle = update_rectangle
                                .map(|rect: InclusiveRectangle| rect.union(&rectangle))
                                .or(Some(rectangle));
                        }
                        CODEC_ID_REMOTEFX => {
                            let mut data = ReadCursor::new(bits.extended_bitmap_data.data);
                            while !data.is_empty() {
                                let (_frame_id, rectangle) = self.rfx_handler.decode(image, &destination, &mut data)?;
                                update_rectangle = update_rectangle
                                    .map(|rect: InclusiveRectangle| rect.union(&rectangle))
                                    .or(Some(rectangle));
                            }
                        }
                        #[cfg(feature = "qoi")]
                        ironrdp_pdu::rdp::capability_sets::CODEC_ID_QOI => {
                            qoi_apply(
                                image,
                                destination,
                                bits.extended_bitmap_data.data,
                                &mut update_rectangle,
                            )?;
                        }
                        #[cfg(feature = "qoiz")]
                        ironrdp_pdu::rdp::capability_sets::CODEC_ID_QOIZ => {
                            let compressed = &bits.extended_bitmap_data.data;
                            let mut input = zstd_safe::InBuffer::around(compressed);
                            let mut data = vec![0; compressed.len() * 4];
                            let mut pos = 0;
                            loop {
                                let mut output = zstd_safe::OutBuffer::around_pos(data.as_mut_slice(), pos);
                                self.zdctx
                                    .decompress_stream(&mut output, &mut input)
                                    .map_err(zstd_safe::get_error_name)
                                    .map_err(|e| reason_err!("zstd", "{}", e))?;
                                pos = output.pos();
                                if pos == output.capacity() {
                                    data.resize(data.capacity() * 2, 0);
                                } else {
                                    break;
                                }
                            }

                            qoi_apply(image, destination, &data, &mut update_rectangle)?;
                        }
                        _ => {
                            warn!("Unsupported codec ID: {}", bits.extended_bitmap_data.codec_id);
                        }
                    }
                }
                SurfaceCommand::FrameMarker(marker) => {
                    trace!(
                        "Frame marker: action {:?} with ID #{}",
                        marker.frame_action,
                        marker.frame_id.unwrap_or(0)
                    );
                    self.marker_processor.process(&marker, output)?;
                }
            }
        }

        Ok(update_rectangle.unwrap_or_else(InclusiveRectangle::empty))
    }
}

#[cfg(feature = "qoi")]
fn qoi_apply(
    image: &mut DecodedImage,
    destination: InclusiveRectangle,
    data: &[u8],
    update_rectangle: &mut Option<InclusiveRectangle>,
) -> SessionResult<()> {
    let (header, decoded) = qoi::decode_to_vec(data).map_err(|e| reason_err!("QOI decode", "{}", e))?;

    // Guard against a decoded buffer that doesn't match the destination
    // rectangle. `apply_rgb24`/`apply_rgba32` derive the row count from the
    // decoded length, and the only bounds check downstream (`rect_fits`)
    // validates the rectangle against the image, not the buffer against the
    // rectangle. A malformed/oversized QOI payload would otherwise drive the
    // per-row index past `self.data` and panic (client-side DoS).
    let channels = match header.channels {
        qoi::Channels::Rgb => 3,
        qoi::Channels::Rgba => 4,
    };
    let expected = usize::from(destination.width()) * usize::from(destination.height()) * channels;
    if decoded.len() != expected {
        return Err(reason_err!(
            "QOI decode",
            "decoded {} bytes, expected {} for {}x{} ({} channels)",
            decoded.len(),
            expected,
            destination.width(),
            destination.height(),
            channels
        ));
    }

    let rectangle = match header.channels {
        qoi::Channels::Rgb => image.apply_rgb24(&decoded, &destination, false)?,
        qoi::Channels::Rgba => image.apply_rgba32(&decoded, &destination, false)?,
    };

    *update_rectangle = update_rectangle
        .as_ref()
        .map(|rect: &InclusiveRectangle| rect.union(&rectangle))
        .or(Some(rectangle));
    Ok(())
}

pub struct ProcessorBuilder {
    pub io_channel_id: u16,
    pub user_channel_id: u16,
    pub share_id: u32,
    /// Ignore server pointer updates.
    pub enable_server_pointer: bool,
    /// Use software rendering mode for pointer bitmap generation. When this option is active,
    /// `UpdateKind::PointerBitmap` will not be generated. Remote pointer will be drawn
    /// via software rendering on top of the output image.
    pub pointer_software_rendering: bool,
    /// Bulk decompressor for server-to-client compressed PDUs.
    /// `None` when compression was not negotiated.
    pub bulk_decompressor: Option<BulkCompressor>,
}

impl ProcessorBuilder {
    pub fn build(self) -> Processor {
        Processor {
            complete_data: CompleteData::new(),
            rfx_handler: rfx::DecodingContext::new(),
            marker_processor: FrameMarkerProcessor::new(self.user_channel_id, self.io_channel_id, self.share_id),
            bitmap_stream_decoder: BitmapStreamDecoder::default(),
            pointer_cache: PointerCache::default(),
            use_system_pointer: true,
            mouse_pos_update: None,
            enable_server_pointer: self.enable_server_pointer,
            pointer_software_rendering: self.pointer_software_rendering,
            bulk_decompressor: self.bulk_decompressor,
            palette: Palette::system_default(),
            #[cfg(feature = "qoiz")]
            zdctx: zstd_safe::DCtx::default(),
        }
    }
}

/// Taille maximale d'une mise à jour reconstituée à partir de fragments : le
/// `MaxRequestSize` que le client annonce (8 Mio, `connection_activation.rs`).
///
/// Correctif local d'Avash : sans borne, un fragment `First` suivi de `Next`
/// sans fin faisait grossir le tampon au débit du lien jusqu'à l'OOM.
const CUMUL_FRAGMENTS_MAX: usize = 8 * 1024 * 1024;

#[derive(Debug, PartialEq)]
struct CompleteData {
    fragmented_data: Option<Vec<u8>>,
}

impl CompleteData {
    fn new() -> Self {
        Self { fragmented_data: None }
    }

    fn process_data(&mut self, data: &[u8], fragmentation: Fragmentation) -> SessionResult<Option<Vec<u8>>> {
        Ok(match fragmentation {
            Fragmentation::Single => {
                self.check_data_is_empty();

                Some(data.to_vec())
            }
            Fragmentation::First => {
                self.check_data_is_empty();
                self.refuser_au_dela(0, data.len())?;

                self.fragmented_data = Some(data.to_vec());

                None
            }
            Fragmentation::Next => {
                self.append_data(data)?;

                None
            }
            Fragmentation::Last => {
                self.append_data(data)?;

                self.fragmented_data.take()
            }
        })
    }

    /// Refuse un cumul qui dépasserait `CUMUL_FRAGMENTS_MAX`, tampon relâché.
    fn refuser_au_dela(&mut self, deja: usize, ajout: usize) -> SessionResult<()> {
        if deja.saturating_add(ajout) > CUMUL_FRAGMENTS_MAX {
            self.fragmented_data = None;
            return Err(reason_err!(
                "Fast-Path",
                "mise à jour fragmentée au-delà de {CUMUL_FRAGMENTS_MAX} octets, refusée"
            ));
        }
        Ok(())
    }

    fn check_data_is_empty(&mut self) {
        if self.fragmented_data.is_some() {
            warn!("Skipping pending Fast-Path Update internal multiple elements data");
            self.fragmented_data = None;
        }
    }

    fn append_data(&mut self, data: &[u8]) -> SessionResult<()> {
        let deja = self.fragmented_data.as_ref().map(Vec::len);
        if let Some(deja) = deja {
            self.refuser_au_dela(deja, data.len())?;
        }
        if let Some(fragmented_data) = self.fragmented_data.as_mut() {
            fragmented_data.extend_from_slice(data);
        } else {
            warn!("Got unexpected Next fragmentation PDU without prior First fragmentation PDU");
        }
        Ok(())
    }
}

struct FrameMarkerProcessor {
    user_channel_id: u16,
    io_channel_id: u16,
    share_id: u32,
}

impl FrameMarkerProcessor {
    fn new(user_channel_id: u16, io_channel_id: u16, share_id: u32) -> Self {
        Self {
            user_channel_id,
            io_channel_id,
            share_id,
        }
    }

    fn process(&mut self, marker: &FrameMarkerPdu, output: &mut WriteBuf) -> SessionResult<()> {
        match marker.frame_action {
            FrameAction::Begin => Ok(()),
            FrameAction::End => {
                ironrdp_pdu::rdp::headers::encode_share_data(
                    self.user_channel_id,
                    self.io_channel_id,
                    self.share_id,
                    ShareDataPdu::FrameAcknowledge(FrameAcknowledgePdu {
                        frame_id: marker.frame_id.unwrap_or(0),
                    }),
                    output,
                )
                .map_err(SessionError::encode)?;

                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests_remplissage {
    use super::retirer_remplissage;

    #[test]
    fn un_bitmap_plus_large_que_le_rectangle_est_recadre() {
        // Deux lignes de 4 pixels annoncées, 3 seulement utiles (1 octet/pixel).
        let mut buf = vec![1, 2, 3, 99, 4, 5, 6, 99];
        retirer_remplissage(&mut buf, 4, 3, 2, 1);
        assert_eq!(buf, vec![1, 2, 3, 4, 5, 6], "le remplissage doit disparaître");
    }

    #[test]
    fn sans_remplissage_le_tampon_est_intact() {
        let avant = vec![1, 2, 3, 4, 5, 6];
        let mut buf = avant.clone();
        retirer_remplissage(&mut buf, 3, 3, 2, 1);
        assert_eq!(buf, avant);
    }

    #[test]
    fn plusieurs_octets_par_pixel_sont_respectes() {
        // 2 pixels annoncés, 1 utile, 3 octets par pixel, 2 lignes.
        let mut buf = vec![1, 2, 3, 9, 9, 9, 4, 5, 6, 9, 9, 9];
        retirer_remplissage(&mut buf, 2, 1, 2, 3);
        assert_eq!(buf, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn un_tampon_trop_court_ne_panique_pas() {
        let mut buf = vec![1, 2, 3];
        retirer_remplissage(&mut buf, 4, 3, 2, 1);
        assert!(buf.len() <= 3);
    }
}

#[cfg(test)]
mod tests_rle_remplissage {
    use ironrdp_graphics::image_processing::PixelFormat;
    use ironrdp_graphics::rle::RlePixelFormat;
    use ironrdp_pdu::geometry::InclusiveRectangle;

    use super::appliquer_bitmap_rle;
    use crate::image::DecodedImage;

    /// Palette où l'indice se lit directement dans le canal rouge : la couleur
    /// obtenue dénonce l'indice qui a servi, donc le décalage de ligne s'il y en a un.
    fn palette_indices() -> [[u8; 3]; 256] {
        let mut couleurs = [[0u8; 3]; 256];
        for (indice, couleur) in couleurs.iter_mut().enumerate() {
            *couleur = [u8::try_from(indice).unwrap(), 0, 0];
        }
        couleurs
    }

    /// Lit le canal rouge de chaque pixel de l'image, ligne par ligne.
    fn rouges(image: &DecodedImage) -> Vec<u8> {
        let [decalage_rouge, ..] = image.pixel_format().channel_offsets();
        image.data().chunks_exact(4).map(|px| px[decalage_rouge]).collect()
    }

    /// Le retrait du remplissage vaut aussi pour le 8 bits indexé : contre un serveur
    /// qui complète ses tuiles (bitmapWidth 4 pour un rectangle de 3), l'image serait
    /// sinon cisaillée en diagonale.
    #[test]
    fn un_bitmap_rle_8_bits_plus_large_que_le_rectangle_ne_part_pas_en_biais() {
        let mut image = DecodedImage::new(PixelFormat::RgbA32, 3, 2);
        let rectangle = InclusiveRectangle {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        };

        // Le décodeur RLE écrit à la largeur du BITMAP : 4 indices par ligne,
        // dont un de remplissage (99) que le rectangle de 3 n'utilise pas.
        let mut buf = vec![1, 2, 3, 99, 4, 5, 6, 99];

        appliquer_bitmap_rle(
            &mut image,
            &mut buf,
            RlePixelFormat::Rgb8,
            4,
            2,
            &rectangle,
            &palette_indices(),
        )
        .expect("l'application du bitmap doit aboutir");

        // Les bitmaps RDP arrivent de bas en haut : la dernière ligne du tampon
        // occupe la première ligne de l'image.
        assert_eq!(
            rouges(&image),
            vec![4, 5, 6, 1, 2, 3],
            "aucun indice de remplissage ne doit se retrouver dans l'image"
        );
    }

    /// Le pendant 16 bits du test ci-dessus : ce chemin-là était déjà correct, il
    /// sert de témoin pour que le regroupement des formats ne le casse pas.
    #[test]
    fn un_bitmap_rle_16_bits_plus_large_que_le_rectangle_ne_part_pas_en_biais() {
        let mut image = DecodedImage::new(PixelFormat::RgbA32, 3, 2);
        let rectangle = InclusiveRectangle {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        };

        // Rouge pur en RGB565 : 0xF800. Deux lignes de trois pixels rouges,
        // suivies chacune d'un pixel de remplissage bleu (0x001F).
        let rouge = [0x00u8, 0xF8];
        let bleu = [0x1Fu8, 0x00];
        let mut buf = Vec::new();
        for _ in 0..2 {
            for _ in 0..3 {
                buf.extend_from_slice(&rouge);
            }
            buf.extend_from_slice(&bleu);
        }

        appliquer_bitmap_rle(
            &mut image,
            &mut buf,
            RlePixelFormat::Rgb16,
            4,
            2,
            &rectangle,
            &[[0u8; 3]; 256],
        )
        .expect("l'application du bitmap doit aboutir");

        assert!(
            rouges(&image).iter().all(|&r| r > 0xF0),
            "tous les pixels doivent être rouges, aucun pixel de remplissage"
        );
    }
}

#[cfg(test)]
mod tests_fragments {
    use super::{CompleteData, CUMUL_FRAGMENTS_MAX};
    use ironrdp_pdu::fast_path::Fragmentation;

    /// Un `First` puis des `Next` sans fin : refusé avant de dépasser le
    /// `MaxRequestSize` annoncé de plus d'un fragment, et le tampon relâché.
    #[test]
    fn des_fragments_sans_fin_sont_refuses() {
        let mut c = CompleteData::new();
        let fragment = vec![0u8; 32 * 1024];
        assert_eq!(c.process_data(&fragment, Fragmentation::First).unwrap(), None);
        let mut refuse = false;
        for _ in 0..(9 * 1024 / 32) {
            match c.process_data(&fragment, Fragmentation::Next) {
                Ok(None) => {}
                Ok(Some(_)) => panic!("rien n'a été annoncé comme dernier fragment"),
                Err(_) => {
                    refuse = true;
                    break;
                }
            }
            let tenu = c.fragmented_data.as_ref().map_or(0, Vec::len);
            assert!(tenu <= CUMUL_FRAGMENTS_MAX, "{tenu} octets retenus");
        }
        assert!(refuse, "9 Mio de fragments acceptés");
        assert_eq!(c.fragmented_data, None, "tampon relâché après le refus");
    }

    /// Une mise à jour fragmentée légitime, même proche de la borne, passe.
    #[test]
    fn une_mise_a_jour_fragmentee_sous_la_borne_passe() {
        let mut c = CompleteData::new();
        let fragment = vec![1u8; 1024 * 1024];
        assert_eq!(c.process_data(&fragment, Fragmentation::First).unwrap(), None);
        for _ in 0..6 {
            assert_eq!(c.process_data(&fragment, Fragmentation::Next).unwrap(), None);
        }
        let complet = c.process_data(&fragment, Fragmentation::Last).unwrap();
        assert_eq!(complet.map(|v| v.len()), Some(CUMUL_FRAGMENTS_MAX));
    }
}
