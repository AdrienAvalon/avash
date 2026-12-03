use core::mem;
use core::net::SocketAddr;
use std::borrow::Cow;
use std::sync::Arc;

use ironrdp_core::{Encode, WriteBuf, decode, encode_vec};
use ironrdp_pdu::x224::X224;
use ironrdp_pdu::{PduHint, gcc, mcs, nego, rdp};
use ironrdp_svc::{StaticChannelSet, StaticVirtualChannel, SvcClientProcessor};
use tracing::{debug, error, info, warn};

use crate::channel_connection::{ChannelConnectionSequence, ChannelConnectionState};
use crate::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationSequence, ConnectionActivationState, DisplayUpdateSupport,
};
use crate::license_exchange::{LicenseExchangeSequence, NoopLicenseCache};
use crate::{
    Config, ConnectorError, ConnectorErrorExt as _, ConnectorErrorKind, ConnectorResult, DesktopSize,
    NegotiationFailure, Sequence, State, Written, encode_x224_packet, general_err, reason_err,
};

#[derive(Debug)]
pub struct ConnectionResult {
    pub io_channel_id: u16,
    pub user_channel_id: u16,
    /// MCS channel ID of the message channel, when one was negotiated.
    pub message_channel_id: Option<u16>,
    pub share_id: u32,
    pub static_channels: StaticChannelSet,
    pub desktop_size: DesktopSize,
    /// Suppress Output et Refresh Rect permis par le serveur (ajout d'Avash,
    /// voir `DisplayUpdateSupport`).
    pub display_updates: DisplayUpdateSupport,
    pub enable_server_pointer: bool,
    pub pointer_software_rendering: bool,
    /// Factory for producing connection activation sequences.
    ///
    /// Used to drive the [Deactivation-Reactivation Sequence] when a Server Deactivate All PDU is
    /// received: produce a fresh sequence, drive it to completion, then drop it.
    ///
    /// [Deactivation-Reactivation Sequence]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/dfc234ce-481a-4674-9a5d-2a7bafb14432
    pub activation_factory: ConnectionActivationFactory,
    /// The bulk compression type that was negotiated, if any.
    pub compression_type: Option<rdp::client_info::CompressionType>,
}

#[derive(Default, Debug)]
#[non_exhaustive]
pub enum ClientConnectorState {
    #[default]
    Consumed,

    ConnectionInitiationSendRequest,
    ConnectionInitiationWaitConfirm {
        requested_protocol: nego::SecurityProtocol,
    },
    EnhancedSecurityUpgrade {
        selected_protocol: nego::SecurityProtocol,
    },
    Credssp {
        selected_protocol: nego::SecurityProtocol,
    },
    BasicSettingsExchangeSendInitial {
        selected_protocol: nego::SecurityProtocol,
    },
    BasicSettingsExchangeWaitResponse {
        connect_initial: mcs::ConnectInitial,
    },
    ChannelConnection {
        io_channel_id: u16,
        channel_connection: ChannelConnectionSequence,
    },
    SecureSettingsExchange {
        io_channel_id: u16,
        user_channel_id: u16,
    },
    ConnectTimeAutoDetection {
        io_channel_id: u16,
        user_channel_id: u16,
    },
    LicensingExchange {
        io_channel_id: u16,
        user_channel_id: u16,
        license_exchange: LicenseExchangeSequence,
    },
    MultitransportBootstrapping {
        io_channel_id: u16,
        user_channel_id: u16,
    },
    CapabilitiesExchange {
        connection_activation: ConnectionActivationSequence,
    },
    ConnectionFinalization {
        connection_activation: ConnectionActivationSequence,
    },
    Connected {
        result: ConnectionResult,
    },
}

impl State for ClientConnectorState {
    fn name(&self) -> &'static str {
        match self {
            Self::Consumed => "Consumed",
            Self::ConnectionInitiationSendRequest => "ConnectionInitiationSendRequest",
            Self::ConnectionInitiationWaitConfirm { .. } => "ConnectionInitiationWaitResponse",
            Self::EnhancedSecurityUpgrade { .. } => "EnhancedSecurityUpgrade",
            Self::Credssp { .. } => "Credssp",
            Self::BasicSettingsExchangeSendInitial { .. } => "BasicSettingsExchangeSendInitial",
            Self::BasicSettingsExchangeWaitResponse { .. } => "BasicSettingsExchangeWaitResponse",
            Self::ChannelConnection { .. } => "ChannelConnection",
            Self::SecureSettingsExchange { .. } => "SecureSettingsExchange",
            Self::ConnectTimeAutoDetection { .. } => "ConnectTimeAutoDetection",
            Self::LicensingExchange { .. } => "LicensingExchange",
            Self::MultitransportBootstrapping { .. } => "MultitransportBootstrapping",
            Self::CapabilitiesExchange {
                connection_activation, ..
            } => connection_activation.state().name(),
            Self::ConnectionFinalization {
                connection_activation, ..
            } => connection_activation.state().name(),
            Self::Connected { .. } => "Connected",
        }
    }

    fn is_terminal(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[derive(Debug)]
pub struct ClientConnector {
    pub config: Config,
    pub state: ClientConnectorState,
    /// The client address to be used in the Client Info PDU.
    pub client_addr: SocketAddr,
    pub static_channels: StaticChannelSet,
    /// MCS message channel ID assigned by the server, once negotiated.
    pub message_channel_id: Option<u16>,
    /// Début de la mesure de bande passante à la connexion, s'il y en a une en cours.
    bw_debut: Option<std::time::Instant>,
    /// Octets reçus depuis le début de cette mesure.
    bw_octets: u32,
}

impl ClientConnector {
    pub fn new(config: Config, client_addr: SocketAddr) -> Self {
        Self {
            bw_debut: None,
            bw_octets: 0,
            config,
            state: ClientConnectorState::ConnectionInitiationSendRequest,
            client_addr,
            static_channels: StaticChannelSet::new(),
            message_channel_id: None,
        }
    }

    #[must_use]
    pub fn with_static_channel<T>(mut self, channel: T) -> Self
    where
        T: SvcClientProcessor + 'static,
    {
        self.static_channels.insert(channel);
        self
    }

    pub fn attach_static_channel<T>(&mut self, channel: T)
    where
        T: SvcClientProcessor + 'static,
    {
        self.static_channels.insert(channel);
    }

    pub fn get_static_channel_processor<T>(&mut self) -> Option<&T>
    where
        T: SvcClientProcessor + 'static,
    {
        self.static_channels
            .get_by_type::<T>()
            .and_then(|channel| channel.channel_processor_downcast_ref())
    }

    pub fn get_static_channel_processor_mut<T>(&mut self) -> Option<&mut T>
    where
        T: SvcClientProcessor + 'static,
    {
        self.static_channels
            .get_by_type_mut::<T>()
            .and_then(|channel| channel.channel_processor_downcast_mut())
    }

    pub fn should_perform_security_upgrade(&self) -> bool {
        matches!(self.state, ClientConnectorState::EnhancedSecurityUpgrade { .. })
    }

    /// # Panics
    ///
    /// Panics if state is not [ClientConnectorState::EnhancedSecurityUpgrade].
    pub fn mark_security_upgrade_as_done(&mut self) {
        assert!(self.should_perform_security_upgrade());
        self.step(&[], &mut WriteBuf::new()).expect("transition to next state");
        debug_assert!(!self.should_perform_security_upgrade());
    }

    pub fn should_perform_credssp(&self) -> bool {
        matches!(self.state, ClientConnectorState::Credssp { .. })
    }

    /// # Panics
    ///
    /// Panics if state is not [ClientConnectorState::Credssp].
    pub fn mark_credssp_as_done(&mut self) {
        assert!(self.should_perform_credssp());
        let res = self.step(&[], &mut WriteBuf::new()).expect("transition to next state");
        debug_assert!(!self.should_perform_credssp());
        assert_eq!(res, Written::Nothing);
    }
}

fn advance_licensing_exchange(
    mut license_exchange: LicenseExchangeSequence,
    io_channel_id: u16,
    user_channel_id: u16,
    input: &[u8],
    output: &mut WriteBuf,
) -> ConnectorResult<(Written, ClientConnectorState)> {
    let written = license_exchange.step(input, output)?;

    let next_state = if license_exchange.state.is_terminal() {
        ClientConnectorState::MultitransportBootstrapping {
            io_channel_id,
            user_channel_id,
        }
    } else {
        ClientConnectorState::LicensingExchange {
            io_channel_id,
            user_channel_id,
            license_exchange,
        }
    };

    Ok((written, next_state))
}

impl Sequence for ClientConnector {
    fn next_pdu_hint(&self) -> Option<&dyn PduHint> {
        match &self.state {
            ClientConnectorState::Consumed => None,
            ClientConnectorState::ConnectionInitiationSendRequest => None,
            ClientConnectorState::ConnectionInitiationWaitConfirm { .. } => Some(&ironrdp_pdu::X224_HINT),
            ClientConnectorState::EnhancedSecurityUpgrade { .. } => None,
            ClientConnectorState::Credssp { .. } => None,
            ClientConnectorState::BasicSettingsExchangeSendInitial { .. } => None,
            ClientConnectorState::BasicSettingsExchangeWaitResponse { .. } => Some(&ironrdp_pdu::X224_HINT),
            ClientConnectorState::ChannelConnection { channel_connection, .. } => channel_connection.next_pdu_hint(),
            ClientConnectorState::SecureSettingsExchange { .. } => None,
            ClientConnectorState::ConnectTimeAutoDetection { .. } => {
                // Wait for input only when a message channel was negotiated, so
                // we can receive connect-time auto-detect requests there. With a
                // message channel the server always sends a PDU next in this phase
                // (a connect-time Auto-Detect Request on the message channel, or
                // the first licensing PDU on the I/O channel), so waiting here
                // cannot stall. Without one, this state reads nothing and
                // transitions straight to licensing.
                if self.message_channel_id.is_some() {
                    Some(&ironrdp_pdu::X224_HINT)
                } else {
                    None
                }
            }
            ClientConnectorState::LicensingExchange { license_exchange, .. } => license_exchange.next_pdu_hint(),
            ClientConnectorState::MultitransportBootstrapping { .. } => None,
            ClientConnectorState::CapabilitiesExchange {
                connection_activation, ..
            } => connection_activation.next_pdu_hint(),
            ClientConnectorState::ConnectionFinalization {
                connection_activation, ..
            } => connection_activation.next_pdu_hint(),
            ClientConnectorState::Connected { .. } => None,
        }
    }

    fn state(&self) -> &dyn State {
        &self.state
    }

    fn step(&mut self, input: &[u8], output: &mut WriteBuf) -> ConnectorResult<Written> {
        let (written, next_state) = match mem::take(&mut self.state) {
            // Invalid state
            ClientConnectorState::Consumed => {
                return Err(general_err!("connector sequence state is consumed (this is a bug)",));
            }

            //== Connection Initiation ==//
            // Exchange supported security protocols and a few other connection flags.
            ClientConnectorState::ConnectionInitiationSendRequest => {
                debug!("Connection Initiation");

                let mut security_protocol = nego::SecurityProtocol::empty();

                if self.config.enable_tls {
                    security_protocol.insert(nego::SecurityProtocol::SSL);
                }

                // Un jeton de routage signifie que nous suivons une redirection.
                // Le serveur d'arrivée n'attend alors ni CredSSP ni TLS simple,
                // mais RDSTLS : c'est ce protocole qui sait consommer le mot de
                // passe chiffré par clé publique que la redirection nous a remis.
                // Sans cette annonce, le serveur ferme sans répondre.
                if matches!(
                    self.config.request_data,
                    Some(nego::NegoRequestData::RoutingToken(_))
                ) {
                    security_protocol.insert(nego::SecurityProtocol::RDSTLS);
                }

                if self.config.enable_credssp {
                    // https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/902b090b-9cb3-4efc-92bf-ee13373371e3
                    // The spec is stating that `PROTOCOL_SSL` "SHOULD" also be set when using `PROTOCOL_HYBRID`.
                    // > PROTOCOL_HYBRID (0x00000002)
                    // > Credential Security Support Provider protocol (CredSSP) (section 5.4.5.2).
                    // > If this flag is set, then the PROTOCOL_SSL (0x00000001) flag SHOULD also be set
                    // > because Transport Layer Security (TLS) is a subset of CredSSP.
                    // However, crucially, it’s not strictly required (not "MUST").
                    // In fact, we purposefully choose to not set `PROTOCOL_SSL` unless `enable_winlogon` is `true`.
                    // This tells the server that we are not going to accept downgrading NLA to TLS security.
                    security_protocol.insert(nego::SecurityProtocol::HYBRID | nego::SecurityProtocol::HYBRID_EX);
                }

                // Avash (ticket #212) : la sécurité RDP standard n'est demandée
                // que sur consentement explicite, après que le serveur l'a
                // retenue de lui-même face à une offre TLS. L'offre est alors
                // vide (PROTOCOL_RDP) et rien d'autre ne l'accompagne : le
                // chiffrement est fait hors du connecteur, par le transcodeur
                // du processus RDP. Voir vendor/README.md.
                if self.config.standard_rdp_security {
                    security_protocol = nego::SecurityProtocol::empty();
                } else if security_protocol.is_standard_rdp_security() {
                    return Err(reason_err!("Initiation", "standard RDP security is not supported",));
                }

                let connection_request = nego::ConnectionRequest {
                    nego_data: self.config.request_data.clone().or_else(|| {
                        self.config
                            .credentials
                            .username()
                            .map(|username| nego::NegoRequestData::cookie(username.to_owned()))
                    }),
                    flags: nego::RequestFlags::empty(),
                    protocol: security_protocol,
                };

                debug!(message = ?connection_request, "Send");

                let written =
                    ironrdp_core::encode_buf(&X224(connection_request), output).map_err(ConnectorError::encode)?;

                (
                    Written::from_size(written)?,
                    ClientConnectorState::ConnectionInitiationWaitConfirm {
                        requested_protocol: security_protocol,
                    },
                )
            }
            ClientConnectorState::ConnectionInitiationWaitConfirm { requested_protocol } => {
                let connection_confirm = decode::<X224<nego::ConnectionConfirm>>(input)
                    .map_err(ConnectorError::decode)
                    .map(|p| p.0)?;

                debug!(message = ?connection_confirm, "Received");

                let (flags, selected_protocol) = match connection_confirm {
                    nego::ConnectionConfirm::Response { flags, protocol } => (flags, protocol),
                    nego::ConnectionConfirm::Failure { code } => {
                        error!(?code, "Received connection failure code");
                        return Err(ConnectorError::new(
                            "negotiation failure",
                            ConnectorErrorKind::Negotiation(NegotiationFailure::from(code)),
                        ));
                    }
                };

                info!(?selected_protocol, ?flags, "Server confirmed connection");

                // Une offre vide (sécurité standard consentie) n'a d'intersection
                // avec rien : elle n'est satisfaite que par une sélection vide.
                let standard_agreed =
                    requested_protocol.is_standard_rdp_security() && selected_protocol.is_standard_rdp_security();
                if !standard_agreed && !selected_protocol.intersects(requested_protocol) {
                    return Err(reason_err!(
                        "Initiation",
                        "client advertised {requested_protocol}, but server selected {selected_protocol}",
                    ));
                }

                (
                    Written::Nothing,
                    ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol },
                )
            }

            //== Upgrade to Enhanced RDP Security ==//
            // NOTE: we assume the selected protocol is never the standard RDP security (RC4).
            // User code should match this variant and perform the appropriate upgrade (TLS handshake, etc).
            ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol } => {
                let next_state = if selected_protocol
                    .intersects(nego::SecurityProtocol::HYBRID | nego::SecurityProtocol::HYBRID_EX)
                {
                    debug!("Begin NLA using CredSSP");
                    ClientConnectorState::Credssp { selected_protocol }
                } else {
                    debug!("CredSSP is disabled, skipping NLA");
                    ClientConnectorState::BasicSettingsExchangeSendInitial { selected_protocol }
                };

                (Written::Nothing, next_state)
            }

            //== CredSSP ==//
            ClientConnectorState::Credssp { selected_protocol } => (
                Written::Nothing,
                ClientConnectorState::BasicSettingsExchangeSendInitial { selected_protocol },
            ),

            //== Basic Settings Exchange ==//
            // Exchange basic settings including Core Data, Security Data and Network Data.
            ClientConnectorState::BasicSettingsExchangeSendInitial { selected_protocol } => {
                debug!("Basic Settings Exchange");

                let client_gcc_blocks =
                    create_gcc_blocks(&self.config, selected_protocol, self.static_channels.values())?;

                let connect_initial =
                    mcs::ConnectInitial::with_gcc_blocks(client_gcc_blocks).map_err(ConnectorError::decode)?;

                debug!(message = ?connect_initial, "Send");

                let written = encode_x224_packet(&connect_initial, output)?;

                (
                    Written::from_size(written)?,
                    ClientConnectorState::BasicSettingsExchangeWaitResponse { connect_initial },
                )
            }
            ClientConnectorState::BasicSettingsExchangeWaitResponse { connect_initial } => {
                let x224_payload = decode::<X224<crate::x224::X224Data<'_>>>(input)
                    .map_err(ConnectorError::decode)
                    .map(|p| p.0)?;
                let connect_response =
                    decode::<mcs::ConnectResponse>(x224_payload.data.as_ref()).map_err(ConnectorError::decode)?;

                debug!(message = ?connect_response, "Received");

                let client_gcc_blocks = connect_initial.conference_create_request.gcc_blocks();

                let server_gcc_blocks = connect_response.conference_create_response.into_gcc_blocks();

                if client_gcc_blocks.security == gcc::ClientSecurityData::no_security()
                    && server_gcc_blocks.security != gcc::ServerSecurityData::no_security()
                {
                    return Err(general_err!("can't satisfy server security settings"));
                }

                self.message_channel_id = server_gcc_blocks
                    .message_channel
                    .as_ref()
                    .map(|data| data.mcs_message_channel_id);

                if server_gcc_blocks.multi_transport_channel.is_some() {
                    warn!("Unexpected MultiTransportChannelData GCC block (not supported)");
                }

                let static_channel_ids = server_gcc_blocks.network.channel_ids;
                let io_channel_id = server_gcc_blocks.network.io_channel;

                debug!(?static_channel_ids, io_channel_id);

                let zipped: Vec<_> = self
                    .static_channels
                    .type_ids()
                    .zip(static_channel_ids.iter().copied())
                    .collect();

                zipped.into_iter().for_each(|(channel, channel_id)| {
                    self.static_channels.attach_channel_id(channel, channel_id);
                });

                let skip_channel_join = server_gcc_blocks
                    .core
                    .optional_data
                    .early_capability_flags
                    .is_some_and(|c| c.contains(gcc::ServerEarlyCapabilityFlags::SKIP_CHANNELJOIN_SUPPORTED));

                (
                    Written::Nothing,
                    ClientConnectorState::ChannelConnection {
                        io_channel_id,
                        channel_connection: if skip_channel_join {
                            ChannelConnectionSequence::skip_channel_join()
                        } else {
                            let mut join_channel_ids = static_channel_ids;
                            join_channel_ids.extend(self.message_channel_id);
                            ChannelConnectionSequence::new(io_channel_id, join_channel_ids)
                        },
                    },
                )
            }

            //== Channel Connection ==//
            // Connect every individual channel.
            ClientConnectorState::ChannelConnection {
                io_channel_id,
                mut channel_connection,
            } => {
                debug!("Channel Connection");
                let written = channel_connection.step(input, output)?;

                let next_state = if let ChannelConnectionState::AllJoined { user_channel_id } = channel_connection.state
                {
                    debug_assert!(channel_connection.state.is_terminal());

                    ClientConnectorState::SecureSettingsExchange {
                        io_channel_id,
                        user_channel_id,
                    }
                } else {
                    ClientConnectorState::ChannelConnection {
                        io_channel_id,
                        channel_connection,
                    }
                };

                (written, next_state)
            }

            //== RDP Security Commencement ==//
            // When using standard RDP security (RC4), a Security Exchange PDU is sent at this point.
            // However, IronRDP does not support this unsecure security protocol (purposefully) and
            // this part of the sequence is not implemented.
            //==============================//

            //== Secure Settings Exchange ==//
            // Send Client Info PDU (information about supported types of compression, username, password, etc).
            ClientConnectorState::SecureSettingsExchange {
                io_channel_id,
                user_channel_id,
            } => {
                debug!("Secure Settings Exchange");

                let client_info = create_client_info_pdu(&self.config, &self.client_addr);

                debug!(message = ?client_info, "Send");

                let written = encode_send_data_request(user_channel_id, io_channel_id, &client_info, output)?;

                (
                    Written::from_size(written)?,
                    ClientConnectorState::ConnectTimeAutoDetection {
                        io_channel_id,
                        user_channel_id,
                    },
                )
            }

            //== Optional Connect-Time Auto-Detection ==//
            // NOTE: IronRDP is not expecting the Auto-Detect Request PDU from server.
            ClientConnectorState::ConnectTimeAutoDetection {
                io_channel_id,
                user_channel_id,
            } => {
                // The server may run Optional Connect-Time Auto-Detection on the
                // message channel before licensing ([MS-RDPBCGR] 1.3.8). When a
                // message channel was negotiated we wait for a PDU here and demux
                // by MCS channel: a PDU on the message channel is never a licensing
                // PDU, so it must not be handed to the licensing sequence. An
                // auto-detect request is answered and we keep listening; any other
                // message-channel PDU is not ours to act on in this phase and is
                // ignored. The first PDU that is not on the message channel (the
                // licensing PDU on the I/O channel) ends the phase. Without a
                // message channel nothing is read and we go straight to licensing,
                // as before.
                // Decode the inbound PDU once and demux on the MCS channel.
                let message_channel_pdu = self.message_channel_id.and_then(|message_channel_id| {
                    let mcs = decode::<X224<mcs::McsMessage<'_>>>(input).ok()?;
                    match mcs.0 {
                        mcs::McsMessage::SendDataIndication(data) if data.channel_id == message_channel_id => {
                            Some((message_channel_id, data))
                        }
                        _ => None,
                    }
                });

                if let Some((message_channel_id, data)) = message_channel_pdu {
                    if let Ok(autodetect) = decode::<rdp::autodetect::AutoDetectReqPdu>(&data.user_data) {
                        let written = respond_to_connect_time_autodetect(
                            autodetect.request,
                            message_channel_id,
                            user_channel_id,
                            output,
                            &mut self.bw_debut,
                            &mut self.bw_octets,
                        )?;
                        (
                            written,
                            ClientConnectorState::ConnectTimeAutoDetection {
                                io_channel_id,
                                user_channel_id,
                            },
                        )
                    } else {
                        // A message-channel PDU we do not handle in this phase (per the
                        // canonical sequence multitransport bootstrap is Phase 8 and
                        // heartbeat is post-connection, both after licensing). Ignore it
                        // and keep listening rather than decoding it as a licensing PDU.
                        (
                            Written::Nothing,
                            ClientConnectorState::ConnectTimeAutoDetection {
                                io_channel_id,
                                user_channel_id,
                            },
                        )
                    }
                } else {
                    let license_exchange = LicenseExchangeSequence::new(
                        io_channel_id,
                        self.config.credentials.username().unwrap_or("").to_owned(),
                        self.config.domain.clone(),
                        self.config.hardware_id.unwrap_or_default(),
                        self.config
                            .license_cache
                            .clone()
                            .unwrap_or_else(|| Arc::new(NoopLicenseCache)),
                    );
                    // If a PDU was read (message channel present) it is the first
                    // licensing PDU; advance the licensing sequence with it now,
                    // through the same helper the LicensingExchange state uses, so
                    // the terminal-state transition lives in one place. Otherwise
                    // nothing was read and the licensing sequence runs from its
                    // first step when the next PDU arrives.
                    if self.message_channel_id.is_some() {
                        advance_licensing_exchange(license_exchange, io_channel_id, user_channel_id, input, output)?
                    } else {
                        (
                            Written::Nothing,
                            ClientConnectorState::LicensingExchange {
                                io_channel_id,
                                user_channel_id,
                                license_exchange,
                            },
                        )
                    }
                }
            }

            //== Licensing ==//
            // Server is sending information regarding licensing.
            // Typically useful when support for more than two simultaneous connections is required (terminal server).
            ClientConnectorState::LicensingExchange {
                io_channel_id,
                user_channel_id,
                license_exchange,
            } => {
                debug!("Licensing Exchange");

                advance_licensing_exchange(license_exchange, io_channel_id, user_channel_id, input, output)?
            }

            //== Optional Multitransport Bootstrapping ==//
            // NOTE: our implementation is not expecting the Auto-Detect Request PDU from server
            ClientConnectorState::MultitransportBootstrapping {
                io_channel_id,
                user_channel_id,
            } => (
                Written::Nothing,
                ClientConnectorState::CapabilitiesExchange {
                    connection_activation: ConnectionActivationSequence::new(
                        self.config.clone(),
                        io_channel_id,
                        user_channel_id,
                    ),
                },
            ),

            //== Capabilities Exchange ==/
            // The server sends the set of capabilities it supports to the client.
            ClientConnectorState::CapabilitiesExchange {
                mut connection_activation,
            } => {
                let written = connection_activation.step(input, output)?;
                match connection_activation.connection_activation_state() {
                    ConnectionActivationState::ConnectionFinalization { .. } => (
                        written,
                        ClientConnectorState::ConnectionFinalization { connection_activation },
                    ),
                    // The inner sequence stays in CapabilitiesExchange when it receives a
                    // Server Deactivate All PDU before the Server Demand Active PDU (sent
                    // by e.g. Windows Server and gnome-remote-desktop); mirror it here and
                    // wait for the next input.
                    ConnectionActivationState::CapabilitiesExchange => (
                        written,
                        ClientConnectorState::CapabilitiesExchange { connection_activation },
                    ),
                    _ => return Err(general_err!("invalid state (this is a bug)")),
                }
            }

            //== Connection Finalization ==//
            // Client and server exchange a few PDUs in order to finalize the connection.
            // Client may send PDUs one after the other without waiting for a response in order to speed up the process.
            ClientConnectorState::ConnectionFinalization {
                mut connection_activation,
            } => {
                let written = connection_activation.step(input, output)?;

                let next_state = if !connection_activation.connection_activation_state().is_terminal() {
                    ClientConnectorState::ConnectionFinalization { connection_activation }
                } else {
                    match connection_activation.connection_activation_state() {
                        ConnectionActivationState::Finalized {
                            desktop_size,
                            share_id,
                            display_updates,
                            enable_server_pointer,
                            pointer_software_rendering,
                        } => ClientConnectorState::Connected {
                            result: ConnectionResult {
                                io_channel_id: connection_activation.io_channel_id(),
                                user_channel_id: connection_activation.user_channel_id(),
                                message_channel_id: self.message_channel_id,
                                share_id,
                                static_channels: mem::take(&mut self.static_channels),
                                desktop_size,
                                display_updates,
                                enable_server_pointer,
                                pointer_software_rendering,
                                activation_factory: ConnectionActivationFactory::new(
                                    self.config.clone(),
                                    connection_activation.io_channel_id(),
                                    connection_activation.user_channel_id(),
                                ),
                                compression_type: self.config.compression_type,
                            },
                        },
                        _ => return Err(general_err!("invalid state (this is a bug)")),
                    }
                };

                (written, next_state)
            }

            //== Connected ==//
            // The client connector job is done.
            ClientConnectorState::Connected { .. } => return Err(general_err!("already connected")),
        };

        self.state = next_state;

        Ok(written)
    }
}

pub fn encode_send_data_request<T: Encode>(
    initiator_id: u16,
    channel_id: u16,
    user_msg: &T,
    buf: &mut WriteBuf,
) -> ConnectorResult<usize> {
    let user_data = encode_vec(user_msg).map_err(ConnectorError::encode)?;

    let pdu = mcs::SendDataRequest {
        initiator_id,
        channel_id,
        user_data: Cow::Owned(user_data),
    };

    let written = ironrdp_core::encode_buf(&X224(pdu), buf).map_err(ConnectorError::encode)?;

    Ok(written)
}

/// Répond à la détection automatique des caractéristiques réseau.
///
/// La version amont ne répondait qu'au RTT, en supposant que « le serveur passe
/// à la licence qu'il reçoive ou non le reste ». Contre un vrai serveur du parc
/// de test, c'est faux : il envoie Bandwidth Measure Start, une charge de
/// 16 Ko, puis Stop — et **attend les résultats**. Sans réponse, la séquence
/// reste suspendue là pour toujours, sans un mot.
///
/// On mesure donc réellement : instant de départ au Start, cumul des octets à
/// chaque charge, et à l'arrêt on renvoie le délai et le volume.
fn respond_to_connect_time_autodetect(
    request: rdp::autodetect::AutoDetectRequest,
    message_channel_id: u16,
    user_channel_id: u16,
    output: &mut WriteBuf,
    bw_debut: &mut Option<std::time::Instant>,
    bw_octets: &mut u32,
) -> ConnectorResult<Written> {
    use ironrdp_pdu::rdp::autodetect::{
        AutoDetectRequest, AutoDetectResponse, AutoDetectRspPdu, BW_RESULTS_CONNECT_TIME,
    };

    match request {
        AutoDetectRequest::RttRequest { sequence_number, .. } => {
            let response = AutoDetectRspPdu::new(AutoDetectResponse::RttResponse { sequence_number });
            let written = encode_send_data_request(user_channel_id, message_channel_id, &response, output)?;
            Written::from_size(written)
        }
        AutoDetectRequest::BandwidthMeasureStart { .. } => {
            *bw_debut = Some(std::time::Instant::now());
            *bw_octets = 0;
            Ok(Written::Nothing)
        }
        AutoDetectRequest::BandwidthMeasurePayload { payload, .. } => {
            *bw_octets = bw_octets.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX));
            Ok(Written::Nothing)
        }
        AutoDetectRequest::BandwidthMeasureStop {
            sequence_number, payload, ..
        } => {
            // À la connexion, l'arrêt transporte lui-même une dernière charge :
            // l'oublier fausserait la mesure d'autant.
            if let Some(p) = payload {
                *bw_octets = bw_octets.saturating_add(u32::try_from(p.len()).unwrap_or(u32::MAX));
            }
            let time_delta_ms = bw_debut
                .take()
                .map(|d| u32::try_from(d.elapsed().as_millis()).unwrap_or(u32::MAX))
                .unwrap_or(0);
            let byte_count = mem::take(bw_octets);
            let response = AutoDetectRspPdu::new(AutoDetectResponse::BandwidthMeasureResults {
                sequence_number,
                response_type: BW_RESULTS_CONNECT_TIME,
                time_delta_ms,
                byte_count,
            });
            let written = encode_send_data_request(user_channel_id, message_channel_id, &response, output)?;
            Written::from_size(written)
        }
        // Le résultat de caractéristiques réseau est purement informatif.
        _ => Ok(Written::Nothing),
    }
}

/// Capacités annoncées dans les données de base du client.
///
/// Extrait en fonction pour être testable : le drapeau du pipeline graphique
/// n'est pas un détail décoratif, et rien ne le protégeait.
fn drapeaux_precoces(max_color_depth: u32) -> gcc::ClientEarlyCapabilityFlags {
    use ironrdp_pdu::gcc::ClientEarlyCapabilityFlags as F;
    let mut d = F::VALID_CONNECTION_TYPE
        | F::SUPPORT_ERR_INFO_PDU
        | F::STRONG_ASYMMETRIC_KEYS
        | F::SUPPORT_NET_CHAR_AUTODETECT
        | F::SUPPORT_SKIP_CHANNELJOIN
        // GNOME Remote Desktop EXIGE que le client annonce le pipeline
        // graphique : sans ce drapeau, il ferme la connexion avant même
        // d'envoyer ServerDemandActive, et le client ne voit qu'une
        // désactivation suivie d'une coupure — sans la moindre explication.
        //
        // L'annoncer ne change rien pour les serveurs qui n'en ont pas besoin :
        // Windows Server 2025, un autre Windows et un xrdp rendent leur image
        // exactement comme avant. Un serveur ne bascule sur EGFX que si le
        // client ouvre aussi le canal dynamique correspondant.
        | F::SUPPORT_DYN_VC_GFX_PROTOCOL;

    // TODO(#136): support for ClientEarlyCapabilityFlags::SUPPORT_STATUS_INFO_PDU

    if max_color_depth == 32 {
        d |= F::WANT_32_BPP_SESSION;
    }
    d
}

#[allow(single_use_lifetimes)] // anonymous lifetimes in `impl Trait` are unstable
fn create_gcc_blocks<'a>(
    config: &Config,
    selected_protocol: nego::SecurityProtocol,
    static_channels: impl Iterator<Item = &'a StaticVirtualChannel>,
) -> ConnectorResult<gcc::ClientGccBlocks> {
    use ironrdp_pdu::gcc::{
        ClientCoreData, ClientCoreOptionalData, ClientGccBlocks, ClientNetworkData,
        ClientSecurityData, ColorDepth, ConnectionType, EncryptionMethod, HighColorDepth, MonitorOrientation,
        RdpVersion, SecureAccessSequence, SupportedColorDepths,
    };

    let max_color_depth = config.bitmap.as_ref().map(|bitmap| bitmap.color_depth).unwrap_or(32);

    // Derive the preferred depth indicator. 32bpp has no highColorDepth value; it is
    // expressed via WANT_32_BPP_SESSION in earlyCapabilityFlags instead.
    let high_color_depth = match max_color_depth {
        15 => HighColorDepth::Rgb555Bpp16,
        16 => HighColorDepth::Rgb565Bpp16,
        24 | 32 => HighColorDepth::Bpp24,
        _ => {
            return Err(reason_err!(
                "create gcc blocks",
                "unsupported color depth: {max_color_depth}"
            ));
        }
    };

    // Advertise all colour depth capabilities unconditionally. The preferred depth is
    // expressed via highColorDepth and WANT_32_BPP_SESSION, not by restricting this
    // bitmask. This lets servers negotiate down without resetting the connection.
    let supported_color_depths = SupportedColorDepths::BPP32
        | SupportedColorDepths::BPP24
        | SupportedColorDepths::BPP16
        | SupportedColorDepths::BPP15;

    let channels = static_channels
        .map(ironrdp_svc::make_channel_definition)
        .collect::<Vec<_>>();

    Ok(ClientGccBlocks {
        core: ClientCoreData {
            version: RdpVersion::V5_PLUS,
            desktop_width: config.desktop_size.width,
            desktop_height: config.desktop_size.height,
            color_depth: ColorDepth::Bpp8, // ignored because we use the optional core data below
            sec_access_sequence: SecureAccessSequence::Del,
            keyboard_layout: config.keyboard_layout,
            client_build: config.client_build,
            client_name: config.client_name.clone(),
            keyboard_type: config.keyboard_type,
            keyboard_subtype: config.keyboard_subtype,
            keyboard_functional_keys_count: config.keyboard_functional_keys_count,
            ime_file_name: config.ime_file_name.clone(),
            optional_data: ClientCoreOptionalData {
                post_beta2_color_depth: Some(ColorDepth::Bpp8), // ignored because we set high_color_depth
                client_product_id: Some(1),
                serial_number: Some(0),
                high_color_depth: Some(high_color_depth),
                supported_color_depths: Some(supported_color_depths),
                early_capability_flags: Some(drapeaux_precoces(max_color_depth)),
                dig_product_id: Some(config.dig_product_id.clone()),
                connection_type: Some(ConnectionType::Lan),
                server_selected_protocol: Some(selected_protocol),
                desktop_physical_width: Some(0),  // 0 per FreeRDP
                desktop_physical_height: Some(0), // 0 per FreeRDP
                desktop_orientation: if config.desktop_size.width > config.desktop_size.height {
                    Some(MonitorOrientation::Landscape.as_u16())
                } else {
                    Some(MonitorOrientation::Portrait.as_u16())
                },
                desktop_scale_factor: Some(config.desktop_scale_factor),
                device_scale_factor: if config.desktop_scale_factor >= 100 && config.desktop_scale_factor <= 500 {
                    Some(100)
                } else {
                    Some(0)
                },
            },
        },
        security: ClientSecurityData {
            // Sécurité standard : seul RC4 à 128 bits est proposé. Les
            // variantes à 40 et 56 bits et FIPS ne sont jamais annoncées.
            encryption_methods: if selected_protocol.is_standard_rdp_security() {
                EncryptionMethod::BIT_128
            } else {
                EncryptionMethod::empty()
            },
            ext_encryption_methods: 0,
        },
        network: if channels.is_empty() {
            None
        } else {
            Some(ClientNetworkData { channels })
        },
        // TODO(#139): support for Some(ClientClusterData { flags: RedirectionFlags::REDIRECTION_SUPPORTED, redirection_version: RedirectionVersion::V4, redirected_session_id: 0, }),
        cluster: None,
        monitor: None,
        // Request the MCS message channel, which carries network auto-detect
        // ([MS-RDPBCGR] 2.2.14) and the multitransport / heartbeat PDUs. The
        // server assigns its ID in Server Message Channel Data.
        message_channel: Some(gcc::ClientMessageChannelData),
        multi_transport_channel: config
            .multitransport_flags
            .map(|flags| gcc::MultiTransportChannelData { flags }),
        monitor_extended: None,
    })
}

fn create_client_info_pdu(config: &Config, client_addr: &SocketAddr) -> rdp::ClientInfoPdu {
    use ironrdp_pdu::rdp::ClientInfoPdu;
    use ironrdp_pdu::rdp::client_info::{
        AddressFamily, ClientInfo, ClientInfoFlags, CompressionType, Credentials, ExtendedClientInfo,
        ExtendedClientOptionalInfo,
    };
    use ironrdp_pdu::rdp::headers::{BasicSecurityHeader, BasicSecurityHeaderFlags};

    let security_header = BasicSecurityHeader {
        flags: BasicSecurityHeaderFlags::INFO_PKT,
    };

    // Default flags for all sessions
    let mut flags = ClientInfoFlags::MOUSE
        | ClientInfoFlags::MOUSE_HAS_WHEEL
        | ClientInfoFlags::UNICODE
        | ClientInfoFlags::DISABLE_CTRL_ALT_DEL
        | ClientInfoFlags::LOGON_NOTIFY
        | ClientInfoFlags::LOGON_ERRORS
        | ClientInfoFlags::VIDEO_DISABLE
        | ClientInfoFlags::ENABLE_WINDOWS_KEY
        | ClientInfoFlags::MAXIMIZE_SHELL;

    if config.autologon {
        flags |= ClientInfoFlags::AUTOLOGON;
    }

    if !config.enable_audio_playback {
        flags |= ClientInfoFlags::NO_AUDIO_PLAYBACK;
    }

    // Advertise bulk compression support if configured
    let compression_type = if let Some(ct) = config.compression_type {
        flags |= ClientInfoFlags::COMPRESSION;
        info!(compression_type = ?ct, "Advertising bulk compression in Client Info PDU");
        ct
    } else {
        CompressionType::K8 // ignored if ClientInfoFlags::COMPRESSION is not set
    };

    let client_info = ClientInfo {
        credentials: Credentials {
            username: config.credentials.username().unwrap_or("").to_owned(),
            password: config.credentials.secret().to_owned(),
            domain: config.domain.clone(),
        },
        code_page: 0, // ignored if the keyboardLayout field of the Client Core Data is set to zero
        flags,
        compression_type,
        alternate_shell: config.alternate_shell.clone(),
        work_dir: config.work_dir.clone(),
        extra_info: ExtendedClientInfo {
            address_family: match client_addr {
                SocketAddr::V4(_) => AddressFamily::INET,
                SocketAddr::V6(_) => AddressFamily::INET_6,
            },
            address: client_addr.ip().to_string(),
            dir: config.client_dir.clone(),
            optional_data: ExtendedClientOptionalInfo::builder()
                .timezone(config.timezone_info.clone())
                .session_id(0)
                .performance_flags(config.performance_flags)
                .build(),
        },
    };

    ClientInfoPdu {
        security_header,
        client_info,
    }
}

#[cfg(test)]
mod tests_autodetect {
    use super::{respond_to_connect_time_autodetect, WriteBuf, Written};
    use ironrdp_pdu::rdp::autodetect::AutoDetectRequest;

    fn stop(seq: u16) -> AutoDetectRequest {
        AutoDetectRequest::BandwidthMeasureStop {
            sequence_number: seq,
            request_type: 0x002B,
            payload: None,
        }
    }

    #[test]
    fn le_debut_et_la_charge_ne_repondent_rien_mais_comptent() {
        let mut out = WriteBuf::new();
        let (mut debut, mut octets) = (None, 0u32);
        let r = respond_to_connect_time_autodetect(
            AutoDetectRequest::BandwidthMeasureStart { sequence_number: 1, request_type: 0x0014 },
            1006, 1007, &mut out, &mut debut, &mut octets,
        )
        .unwrap();
        assert!(matches!(r, Written::Nothing));
        assert!(debut.is_some(), "l'instant de départ doit être retenu");

        respond_to_connect_time_autodetect(
            AutoDetectRequest::BandwidthMeasurePayload { sequence_number: 1, payload: vec![0; 1500] },
            1006, 1007, &mut out, &mut debut, &mut octets,
        )
        .unwrap();
        respond_to_connect_time_autodetect(
            AutoDetectRequest::BandwidthMeasurePayload { sequence_number: 1, payload: vec![0; 500] },
            1006, 1007, &mut out, &mut debut, &mut octets,
        )
        .unwrap();
        assert_eq!(octets, 2000, "les charges doivent s'additionner");
    }

    #[test]
    fn l_arret_repond_et_remet_le_compteur_a_zero() {
        let mut out = WriteBuf::new();
        let (mut debut, mut octets) = (Some(std::time::Instant::now()), 4096u32);
        let r = respond_to_connect_time_autodetect(stop(7), 1006, 1007, &mut out, &mut debut, &mut octets).unwrap();
        // C'est CE message manquant qui laissait la connexion suspendue sans fin.
        assert!(!matches!(r, Written::Nothing), "l'arrêt doit produire une réponse");
        assert_eq!(octets, 0);
        assert!(debut.is_none());
    }

    #[test]
    fn un_arret_sans_debut_ne_panique_pas() {
        // Un serveur peut envoyer l'arrêt sans début : cela doit répondre, pas planter.
        let mut out = WriteBuf::new();
        let (mut debut, mut octets) = (None, 0u32);
        let r = respond_to_connect_time_autodetect(stop(1), 1006, 1007, &mut out, &mut debut, &mut octets).unwrap();
        assert!(!matches!(r, Written::Nothing));
    }

    #[test]
    fn la_charge_portee_par_l_arret_est_comptee() {
        let mut out = WriteBuf::new();
        let (mut debut, mut octets) = (Some(std::time::Instant::now()), 1000u32);
        let arret = AutoDetectRequest::BandwidthMeasureStop {
            sequence_number: 3,
            request_type: 0x002B,
            payload: Some(vec![0; 250]),
        };
        // On lit le compteur au moment de répondre : il doit inclure ces 250 octets.
        respond_to_connect_time_autodetect(arret, 1006, 1007, &mut out, &mut debut, &mut octets).unwrap();
        assert_eq!(octets, 0, "le compteur est remis à zéro après la réponse");
        assert!(!out.filled().is_empty(), "une réponse doit avoir été écrite");
    }
}

#[cfg(test)]
mod tests_capacites_precoces {
    use super::drapeaux_precoces;
    use ironrdp_pdu::gcc::ClientEarlyCapabilityFlags as F;

    /// Ce drapeau n'est pas un détail : sans lui, GNOME Remote Desktop ferme la
    /// connexion avant d'envoyer `ServerDemandActive`, sans un mot. Il a fallu
    /// des heures, et une recherche sur le web, pour l'identifier.
    ///
    /// GNOME Remote Desktop ne peut pas être mis en conteneur — il lui faut un
    /// compositeur et une sortie virtuelle, donc une session GNOME entière. Le
    /// parc ne peut donc pas rejouer ce serveur. Ce test garde au moins la
    /// propriété qui compte : que nous continuions à l'annoncer.
    #[test]
    fn le_pipeline_graphique_est_toujours_annonce() {
        for profondeur in [8, 16, 24, 32] {
            assert!(
                drapeaux_precoces(profondeur).contains(F::SUPPORT_DYN_VC_GFX_PROTOCOL),
                "sans ce drapeau, GNOME Remote Desktop referme la connexion sans explication"
            );
        }
    }

    #[test]
    fn le_32_bits_n_est_demande_qu_en_32_bits() {
        assert!(drapeaux_precoces(32).contains(F::WANT_32_BPP_SESSION));
        assert!(!drapeaux_precoces(24).contains(F::WANT_32_BPP_SESSION));
    }
}

#[cfg(test)]
mod tests_securite_standard {
    use ironrdp_core::{decode, encode_vec, WriteBuf};
    use ironrdp_pdu::gcc::EncryptionMethod;
    use ironrdp_pdu::nego;
    use ironrdp_pdu::x224::X224;

    use super::{create_gcc_blocks, ClientConnector, ClientConnectorState};
    use crate::{Config, Credentials, DesktopSize, Sequence as _};

    fn config(standard: bool) -> Config {
        Config {
            desktop_size: DesktopSize {
                width: 1024,
                height: 768,
            },
            desktop_scale_factor: 0,
            enable_tls: true,
            enable_credssp: true,
            standard_rdp_security: standard,
            credentials: Credentials::UsernamePassword {
                username: "essai".to_owned(),
                password: String::new(),
            },
            domain: None,
            client_build: 0,
            client_name: "essai".to_owned(),
            keyboard_type: ironrdp_pdu::gcc::KeyboardType::IbmEnhanced,
            keyboard_subtype: 0,
            keyboard_functional_keys_count: 12,
            keyboard_layout: 0x040C,
            ime_file_name: String::new(),
            bitmap: None,
            dig_product_id: String::new(),
            client_dir: String::new(),
            alternate_shell: String::new(),
            work_dir: String::new(),
            platform: ironrdp_pdu::rdp::capability_sets::MajorPlatformType::UNIX,
            hardware_id: None,
            request_data: None,
            autologon: false,
            enable_audio_playback: false,
            performance_flags: ironrdp_pdu::rdp::client_info::PerformanceFlags::default(),
            license_cache: None,
            timezone_info: ironrdp_pdu::rdp::client_info::TimezoneInfo::default(),
            compression_type: None,
            enable_server_pointer: false,
            pointer_software_rendering: true,
            multitransport_flags: None,
        }
    }

    fn connecteur(standard: bool) -> ClientConnector {
        ClientConnector::new(config(standard), "127.0.0.1:0".parse().unwrap())
    }

    /// Envoie la requête de négociation et rend les protocoles demandés.
    fn protocoles_demandes(c: &mut ClientConnector) -> nego::SecurityProtocol {
        let mut sortie = WriteBuf::new();
        c.step(&[], &mut sortie).unwrap();
        let requete = decode::<X224<nego::ConnectionRequest>>(sortie.filled()).unwrap();
        requete.0.protocol
    }

    fn confirmation(protocol: nego::SecurityProtocol) -> Vec<u8> {
        encode_vec(&X224(nego::ConnectionConfirm::Response {
            flags: nego::ResponseFlags::empty(),
            protocol,
        }))
        .unwrap()
    }

    /// Avash, ticket #212. Sans le réglage, rien ne change : la sécurité
    /// standard n'est jamais demandée, et un serveur qui la retient est une
    /// erreur (c'est le message que le processus RDP reconnaît pour poser la
    /// question à l'utilisateur).
    #[test]
    fn sans_le_reglage_la_securite_standard_reste_une_erreur() {
        let mut c = connecteur(false);
        let demandes = protocoles_demandes(&mut c);
        assert!(demandes.contains(nego::SecurityProtocol::SSL | nego::SecurityProtocol::HYBRID));
        let e = c
            .step(&confirmation(nego::SecurityProtocol::empty()), &mut WriteBuf::new())
            .unwrap_err();
        assert!(
            format!("{e:?} {e}").contains("but server selected STANDARD_RDP_SECURITY"),
            "{e:?}"
        );
    }

    /// Avec le réglage, la requête ne porte AUCUN protocole, même si TLS et
    /// NLA sont activés par ailleurs, et la sélection vide du serveur est
    /// acceptée : le connecteur attend alors la « montée en sécurité », que
    /// l'appelant remplace par son transcodeur.
    #[test]
    fn avec_le_reglage_l_offre_est_vide_et_la_selection_vide_acceptee() {
        let mut c = connecteur(true);
        assert!(protocoles_demandes(&mut c).is_standard_rdp_security());
        c.step(&confirmation(nego::SecurityProtocol::empty()), &mut WriteBuf::new())
            .unwrap();
        assert!(matches!(
            c.state,
            ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol }
                if selected_protocol.is_standard_rdp_security()
        ));
    }

    /// Un serveur qui répond TLS à une offre vide sort de la négociation
    /// convenue : refusé, on ne monte pas une sécurité que l'on n'a pas offerte.
    #[test]
    fn une_selection_hors_de_l_offre_vide_est_refusee() {
        let mut c = connecteur(true);
        protocoles_demandes(&mut c);
        assert!(c
            .step(&confirmation(nego::SecurityProtocol::SSL), &mut WriteBuf::new())
            .is_err());
    }

    /// Seul RC4 à 128 bits est annoncé en sécurité standard, et aucune
    /// méthode de chiffrement RDP ne l'est sous TLS ou NLA.
    #[test]
    fn seul_rc4_128_bits_est_annonce_et_seulement_en_securite_standard() {
        let blocs = |protocole| create_gcc_blocks(&config(true), protocole, core::iter::empty()).unwrap();
        assert_eq!(
            blocs(nego::SecurityProtocol::empty()).security.encryption_methods,
            EncryptionMethod::BIT_128
        );
        for protocole in [nego::SecurityProtocol::SSL, nego::SecurityProtocol::HYBRID] {
            assert_eq!(blocs(protocole).security.encryption_methods, EncryptionMethod::empty());
        }
    }
}
