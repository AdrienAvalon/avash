use alloc::vec::Vec;
use core::cmp;

use ironrdp_core::{DecodeResult, cast_length, invalid_field_err};
use tracing::error;

use crate::pdu::{DataFirstPdu, DataPdu, DrdynvcDataPdu};

/// Taille maximale d'un message de canal dynamique reconstitué.
///
/// Correctif local d'Avash : la taille totale vient du champ `Length` de
/// `DATA_FIRST` (un `u32` du serveur), et le tampon grossissait jusqu'à elle,
/// 4 Gio par canal. 16 Mio, comme le réassemblage d'un canal statique
/// (`ironrdp-svc`, `REASSEMBLAGE_MAX`), couvrent tout message légitime.
pub(crate) const MESSAGE_MAX: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct CompleteData {
    total_size: usize,
    data: Vec<u8>,
}

impl CompleteData {
    pub(crate) fn new() -> Self {
        Self {
            total_size: 0,
            data: Vec::new(),
        }
    }

    pub(crate) fn process_data(&mut self, pdu: DrdynvcDataPdu) -> DecodeResult<Option<Vec<u8>>> {
        match pdu {
            DrdynvcDataPdu::DataFirst(data_first) => self.process_data_first_pdu(data_first),
            DrdynvcDataPdu::Data(data) => self.process_data_pdu(data),
        }
    }

    fn process_data_first_pdu(&mut self, data_first: DataFirstPdu) -> DecodeResult<Option<Vec<u8>>> {
        let total_data_size: DecodeResult<_> = cast_length!("DataFirstPdu::length", data_first.length());
        let total_data_size = total_data_size?;
        if self.total_size != 0 || !self.data.is_empty() {
            error!("Incomplete DVC message, it will be skipped");

            self.data.clear();
        }
        if total_data_size > MESSAGE_MAX {
            self.total_size = 0;
            self.data = Vec::new();
            return Err(invalid_field_err!(
                "DataFirstPdu",
                "length",
                "message de canal dynamique au-delà de 16 Mio, refusé"
            ));
        }

        if total_data_size == data_first.data().len() {
            Ok(Some(data_first.into_data()))
        } else {
            self.total_size = total_data_size;
            self.data = data_first.into_data();

            Ok(None)
        }
    }

    fn process_data_pdu(&mut self, mut data: DataPdu) -> DecodeResult<Option<Vec<u8>>> {
        if self.total_size == 0 && self.data.is_empty() {
            // message is not fragmented
            return Ok(Some(data.into_data()));
        }

        // The message is fragmented and needs to be reassembled.
        match self.data.len().checked_add(data.data().len()) {
            Some(actual_data_length) => {
                match actual_data_length.cmp(&(self.total_size)) {
                    cmp::Ordering::Less => {
                        // this is one of the fragmented messages, just append it
                        self.data.append(data.data_mut());
                        Ok(None)
                    }
                    cmp::Ordering::Equal => {
                        // this is the last fragmented message, need to return the whole reassembled message
                        self.total_size = 0;
                        self.data.append(data.data_mut());
                        Ok(Some(self.data.drain(..).collect()))
                    }
                    cmp::Ordering::Greater => {
                        error!("Actual DVC message size is grater than expected total DVC message size");
                        self.total_size = 0;
                        self.data.clear();
                        Ok(None)
                    }
                }
            }
            _ => Err(invalid_field_err!("DVC message", "data", "overflow occurred")),
        }
    }
}

#[cfg(test)]
mod tests_reassemblage {
    use super::{CompleteData, MESSAGE_MAX};
    use crate::pdu::{DataFirstPdu, DataPdu, DrdynvcDataPdu};
    use alloc::vec;

    /// Un `DATA_FIRST` annonçant 1 Gio est refusé d'emblée, et les `DATA`
    /// qui suivent ne s'accumulent pas.
    #[test]
    fn un_data_first_geant_est_refuse_sans_accumuler() {
        let mut c = CompleteData::new();
        let premier = DrdynvcDataPdu::DataFirst(DataFirstPdu::new(1, 1 << 30, vec![0u8; 1024]));
        assert!(c.process_data(premier).is_err());
        for _ in 0..100 {
            let suite = DrdynvcDataPdu::Data(DataPdu::new(1, vec![0u8; 1024 * 1024]));
            // Sans message en cours, un DATA passe tel quel : rien ne s'empile.
            let rendu = c.process_data(suite).expect("message isolé");
            assert!(rendu.is_some());
            assert!(c.data.is_empty() && c.total_size == 0);
        }
    }

    /// Un message fragmenté de taille légitime se reconstitue toujours.
    #[test]
    fn un_message_fragmente_sous_la_borne_passe() {
        let mut c = CompleteData::new();
        let total = 3 * 1024;
        let premier = DrdynvcDataPdu::DataFirst(DataFirstPdu::new(1, u32::try_from(total).unwrap(), vec![1u8; 1024]));
        assert_eq!(c.process_data(premier).unwrap(), None);
        let suite = DrdynvcDataPdu::Data(DataPdu::new(1, vec![2u8; 1024]));
        assert_eq!(c.process_data(suite).unwrap(), None);
        let fin = DrdynvcDataPdu::Data(DataPdu::new(1, vec![3u8; 1024]));
        assert_eq!(c.process_data(fin).unwrap().map(|v| v.len()), Some(total));
        assert!(MESSAGE_MAX >= 16 * 1024 * 1024);
    }
}
