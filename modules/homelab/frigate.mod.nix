# NVR with on-host object detection for Reolink and Tapo cameras. go2rtc
# connects to each camera once and restreams on loopback; Frigate records
# the full-res stream and detects on the sub-stream.
#
# One `frigate` camera account, its password from envFile. go2rtc expands
# ${VARS} while Frigate expands {FRIGATE_*}.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.frigate;
  flake.nixosModules.frigate =
    {
      config,
      lib,
      ...
    }:
    let
      inherit (lib.attrsets) concatMapAttrs genAttrs mapAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.modules) mkAfter;
      inherit (lib.options) mkOption;
      inherit (lib.strings) concatStringsSep;

      inherit (lib.ship) fences;
      inherit (lib.ship.topology) hostTailnetAddr;
      cfg = config.shipCameras;

      lanFence = {
        IPAddressAllow = fences.loopback ++ cfg.lanSubnets;
        IPAddressDeny = "any";
      };

      # go2rtc connects; Frigate only needs to know the restreams exist.
      streamsWith =
        pass:
        (
          cfg.reolink
          |> concatMapAttrs (
            name: ip: {
              ${name} = singleton "rtsp://frigate:${pass}@${ip}:554/h264Preview_01_main";
              "${name}_sub" = singleton "rtsp://frigate:${pass}@${ip}:554/h264Preview_01_sub";
            }
          )
        )
        // (
          cfg.tapo
          |> concatMapAttrs (
            name: ip: {
              ${name} = singleton "rtsp://frigate:${pass}@${ip}:554/stream1";
              "${name}_sub" = singleton "rtsp://frigate:${pass}@${ip}:554/stream2";
            }
          )
        );

      frigateCamera = detect: name: _: {
        # An offline camera keeps its config but Frigate stops dialing it,
        # instead of restarting its ffmpeg every second.
        enabled = !(lib.lists.elem name cfg.offline);
        motion.mask = cfg.motionMasks.${name} or [ ];
        ffmpeg.inputs = [
          {
            path = "rtsp://127.0.0.1:8554/${name}";
            input_args = "preset-rtsp-restream";
            roles = singleton "record";
          }
          {
            path = "rtsp://127.0.0.1:8554/${name}_sub";
            input_args = "preset-rtsp-restream";
            roles = singleton "detect";
          }
        ];
        inherit detect;
      };
    in
    {
      options.shipCameras = {
        reolink = mkOption {
          type = lib.types.attrsOf lib.types.str;
          default = { };
          example = {
            front = "192.168.1.201";
          };
          description = "Reolink cameras (RLC-520A pattern): name → IP.";
        };

        tapo = mkOption {
          type = lib.types.attrsOf lib.types.str;
          default = { };
          description = "Tapo cameras (C225 pattern): name → IP.";
        };

        offline = mkOption {
          type = lib.types.listOf lib.types.str;
          default = [ ];
          example = [ "cam1" ];
          description = "Cameras kept in the config but disabled in Frigate until they return.";
        };

        motionMasks = mkOption {
          type = lib.types.attrsOf (lib.types.listOf lib.types.str);
          default = { };
          example = {
            tapo1 = [ "0,0,0.4,0,0.4,0.06,0,0.06" ];
          };
          description = ''
            Per camera, polygons Frigate ignores for motion, as relative
            x,y pairs (0-1). Masking what always moves (an overlay clock, a
            crib mobile) stops a camera from detecting non-stop.
          '';
        };

        lanSubnets = mkOption {
          type = lib.types.listOf lib.types.str;
          default = [ ];
          example = singleton "192.168.1.0/24";
          description = "Subnets the cameras live on.";
        };

        envFile = mkOption {
          type = lib.types.str;
          description = "agenix env file with the FRIGATE_* camera credentials.";
        };
      };

      config = {
        services.go2rtc = {
          enable = true;
          settings = {
            # go2rtc offers only same-origin or "*", and proxied
            # websockets arrive with a browser Origin that cannot match
            # this host. The fence is elsewhere: the listen is
            # loopback-only, and both routes to it — HA's server-side
            # proxy and Frigate's auth_request vhost — authenticate
            # before go2rtc sees a frame.
            api = {
              listen = "127.0.0.1:1984";
              origin = "*";
            };
            rtsp.listen = "127.0.0.1:8554";
            # WebRTC negotiates browser-to-go2rtc over tailscale0; binding the
            # tailnet IP directly enables UDP (pion skips TUN interfaces on
            # wildcard binds) and stops advertising unreachable LAN/link-local IPs.
            webrtc = {
              listen = "${hostTailnetAddr}:8555";
              candidates = singleton "${hostTailnetAddr}:8555";
            };
            streams = streamsWith "\${FRIGATE_RTSP_PASSWORD}";
          };
        };
        systemd.services.go2rtc = {
          after = [
            "tailscaled.service"
            "network-online.target"
          ];
          wants = singleton "tailscaled.service";
          serviceConfig = lanFence // {
            EnvironmentFile = cfg.envFile;
            # Plus the tailnet, for the direct WebRTC negotiation.
            IPAddressAllow = lanFence.IPAddressAllow ++ singleton fences.tailnet;
            Restart = "on-failure";
            RestartSec = "2s";
          };
        };

        services.frigate = {
          enable = true;
          hostname = "frigate.${config.shipProxy.domain}";
          vaapiDriver = "radeonsi";

          # The build-time validator cannot expand {FRIGATE_*}; config
          # errors surface in the unit log instead.
          checkConfig = false;

          settings = {
            # Frigate must know the external go2rtc's streams or its UI
            # never offers MSE/WebRTC.
            go2rtc.streams = streamsWith "{FRIGATE_RTSP_PASSWORD}";

            mqtt = {
              enabled = true;
              host = "127.0.0.1";
            };

            ffmpeg.hwaccel_args = "preset-vaapi";
            # Frigate's preset-record-generic-audio-aac, less SEI units: the
            # Tapo main streams carry truncated ones (type 764) that ffmpeg
            # skips but Chromium's decoder stops on, so a recording would
            # not play in a browser past its first seconds.
            ffmpeg.output_args.record = concatStringsSep " " [
              "-f segment -segment_time 10 -segment_format mp4"
              "-reset_timestamps 1 -strftime 1"
              "-c:v copy -bsf:v filter_units=remove_types=6 -c:a aac"
            ];

            detectors.cpu1 = {
              type = "cpu";
              num_threads = 2;
            };

            # Keep Frigate lean as a headless recorder and tracker behind hob.
            birdseye.enabled = false;
            audio.enabled = false;
            telemetry.stats = {
              intel_gpu_stats = false;
              network_bandwidth = false;
            };

            objects.track = [
              "person"
              "car"
              "dog"
              "cat"
            ];

            record = {
              enabled = true;
              retain = {
                days = 7;
                mode = "motion";
              };
              alerts.retain.days = 14;
              detections.retain.days = 14;
            };
            snapshots.enabled = true;

            cameras =
              # RLC-520A sub-stream is 640x480.
              (
                cfg.reolink
                |> mapAttrs (frigateCamera {
                  enabled = true;
                  width = 640;
                  height = 480;
                })
              )
              # C225 sub-stream is 640x360; pan/tilt over ONVIF on 2020.
              // (
                cfg.tapo
                |> mapAttrs (
                  name: ip:
                  frigateCamera {
                    enabled = true;
                    width = 640;
                    height = 360;
                  } name ip
                  // {
                    onvif = {
                      host = ip;
                      port = 2020;
                      user = "frigate";
                      password = "{FRIGATE_RTSP_PASSWORD}";
                    };
                  }
                )
              );
          };
        };
        systemd.services.frigate.serviceConfig = lanFence // {
          EnvironmentFile = cfg.envFile;
          # Frigate assumes this cache subdirectory exists, as its upstream
          # container tmpfs provides; review previews fail without it.
          CacheDirectory = singleton "frigate/preview_frames";
          # Gently reclaim page and buffer cache so idle retention does not balloon.
          MemoryHigh = "1536M";
        };

        # Work around nixpkgs' Frigate 0.18 nginx module: its
        # $frigate_forward_upgrade map checks upstream names (mqtt_ws|jsmpeg|go2rtc)
        # without NixOS's `frigate-` prefix, stripping Upgrade/Connection headers on
        # WebSocket routes. Emit the headers only while upstream's map is empty so
        # a future nixpkgs fix won't produce duplicate headers.
        services.nginx.appendHttpConfig = ''
          map "$frigate_forward_upgrade:$http_upgrade" $frigate_upgrade_fallback {
            volatile;
            default "";
            "~*^:websocket$" "websocket";
          }
          map "$frigate_forward_connection:$frigate_upgrade_fallback" $frigate_connection_fallback {
            volatile;
            default "";
            ":websocket" "Upgrade";
          }
        '';

        services.nginx.virtualHosts.${config.services.frigate.hostname} = {
          useACMEHost = config.shipProxy.domain;
          forceSSL = true;
          # Upstream nixpkgs also dropped proxyWebsockets (and thus HTTP/1.1) on
          # Frigate's WebSocket routes; setting it at server scope restores upgrades
          # without conflicting if nixpkgs later adds it per-location.
          extraConfig = mkAfter ''
            proxy_http_version 1.1;
          '';
          locations =
            genAttrs
              [
                "/ws"
                "/live/jsmpeg"
                "/live/mse/api/ws"
                "/live/webrtc/api/ws"
                "/api/go2rtc/webrtc"
              ]
              (_: {
                extraConfig = mkAfter ''
                  proxy_set_header Upgrade $frigate_upgrade_fallback;
                  proxy_set_header Connection $frigate_connection_fallback;
                '';
              });
        };

        # Carries Frigate events to Home Assistant.
        services.mosquitto = {
          enable = true;
          listeners = singleton {
            address = "127.0.0.1";
            port = 1883;
            # Loopback is the fence; anonymous means full access.
            settings.allow_anonymous = true;
          };
        };
        systemd.services.mosquitto.serviceConfig = {
          IPAddressAllow = fences.loopback;
          IPAddressDeny = "any";
        };
      };
    };
}
