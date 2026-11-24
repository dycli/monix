# water — Threadripper PRO 9965WX, 96GB RAM, Radeon 7900 XTX.
# Always-on homelab with a manually started desktop session.
{
  self,
  lib,
  ...
}:
{
  imports = lib.lists.singleton (
    lib.ship.host "water" (
      { pkgs, ... }:
      let
        harnessMemory = {
          high = "44G";
          maximum = "48G";
          swap = "12G";
        };
      in
      {
        imports = [
          self.nixosModules.lab
          self.nixosModules.desktop
          self.nixosModules.hyprland
          self.nixosModules.dev
          self.nixosModules.gaming
          self.nixosModules.creative
          self.nixosModules.davinci-resolve
          self.nixosModules.agent-desktops
          self.nixosModules.radeon-7900xtx
          self.nixosModules.inference-radeon-24gb
          self.nixosModules.inference-client
          ./credentials.nix
          ./nas-storage.nix
        ];

        primaryUser = "katara";
        users.users.katara.uid = 1000;

        # The homelab starts at boot; Hyprland starts only after a local login.
        services.displayManager.autoLogin.enable = false;
        kestrel.allowSleep = false;
        kestrel.idle = {
          lockEnabled = true;
          lockMinutes = 10;
          displayOffEnabled = true;
          displayOffMinutes = 10;
        };

        nixpkgs.hostPlatform = "x86_64-linux";

        boot.initrd.availableKernelModules = [
          "nvme"
          "xhci_pci"
          "ahci"
          "usbhid"
          "usb_storage"
          "sd_mod"
        ];
        boot.kernelModules = lib.lists.singleton "kvm-amd";
        hardware.cpu.amd.updateMicrocode = true;
        hardware.enableRedistributableFirmware = true;
        hardware.amdgpu.opencl.enable = true;

        # Builds use every core, at idle priority, and run in a memory fence:
        # past it a build fails, never the services beside it. Jobs are what
        # cost memory: one release rustc of Libri's daemon peaks at 4.4 GB.
        # Eight jobs of six cores fill all 48 threads (jobs × cores, the Nix
        # manual's sizing) and could ask ~35 GB if eight rustc linked at
        # once; the default (48 jobs, each on every core) linked enough Rust
        # at once to thrash the desktop. MemoryHigh slows builds well before
        # the rest of the machine swaps.
        nix.daemonCPUSchedPolicy = "idle";
        nix.daemonIOSchedClass = "idle";
        # Builds keep their eight jobs; the fence is memory. Nix's builds
        # (23.5 GB at their Nov 13 peak) and Libri's workers (capped at 48G
        # below) stay together under the slice's MemoryHigh, past which the
        # kernel throttles everything in work.slice, Libri's daemon with it
        # (the slice reached 61G that night and the page froze). Past
        # MemoryHigh builds slow; past MemoryMax the kernel kills a rustc.
        nix.settings.max-jobs = 8;
        nix.settings.cores = 6;
        systemd.services.nix-daemon.serviceConfig = {
          MemoryHigh = "22G";
          MemoryMax = "28G";
        };
        # Builds and the agents that start them share one budget, so
        # together they can't take the memory the desktop and services
        # need: two flake checks, six rustc and the chats fill RAM and zram
        # and freeze the host. Past MemoryHigh the slice
        # slows; past MemoryMax the kernel kills its largest process (a
        # rustc or an evaluator), not the host. Swap is capped because zram
        # spends RAM too: at the 3.6x zstd ratio Water's zram shows, 16G of
        # swap holds about 4.5G of RAM, so the slice at its MemoryHigh and
        # a full swap still leave the desktop and services 15G.
        systemd.slices.work.sliceConfig = {
          MemoryMin = "1G";
          MemoryHigh = "74G";
          MemoryMax = "80G";
          MemorySwapMax = "16G";
        };
        systemd.services.nix-daemon.serviceConfig.Slice = "work.slice";

        # The chats' own cargo and evaluators run in paseo, outside the
        # daemon's fence; paseo has peaked at 16G with 11G in zram.
        # MemoryHigh only slows it past 24G; no MemoryMax, so a chat is
        # never killed for a build beside it.
        # A deploy never restarts it: that would end every chat and its long
        # runs. A new paseo takes over at the next manual restart or boot.
        systemd.services.paseo = {
          serviceConfig.MemoryHigh = "24G";
          serviceConfig.Slice = "work.slice";
          restartIfChanged = false;
        };
        # Libri's workers run cargo, Gradle and QEMU, so they share that budget:
        # of its 93.7G the slice's 80G leaves the desktop and services 13.7G at
        # the least (4G is what they hold today) and starts slowing the slice
        # at 74G, with zram behind both. The legacy and core harnesses each
        # have their own cap, with the work.slice limit bounding the total.
        # Inside it, the chat comes first. Libri gets its cgroup delegated:
        # the daemon (112 MB) runs in the `server` leaf and every harness,
        # with all it starts, in `harness` beside it (Libri's cgroup.rs). The
        # server's memory is protected and its CPU and IO weigh fifty times
        # the harnesses', and the service outweighs the builds beside it, so
        # under load the agents and their compiles slow first, not the page.
        systemd.services.libri = {
          serviceConfig = {
            Slice = "work.slice";
            Delegate = true;
            DelegateSubgroup = "server";
            # The daemon's guarantee reaches it only through every ancestor:
            # the slice's and the unit's minimum carry the server leaf's.
            MemoryMin = "1G";
            MemoryLow = "1G";
            # The libri module bounds the whole unit at 12G, which once the
            # harnesses filled it throttled the daemon with them; the bound
            # is the harness cgroup's here.
            MemoryHigh = lib.modules.mkForce "infinity";
            CPUWeight = 1000;
            IOWeight = 1000;
          };
        };
        # Stage 2 serves Dylan's address: the gateway and its web view at
        # si.su.is, and still at core.su.is for what was paired there. Today's
        # Libri stays at legacy.su.is and on its tailnet port, and withholds
        # its own tools the add-ons take over (libri.mod.nix). The add-ons
        # that need no key Water lacks run, each with its own store under the
        # core's state.
        libri.site.subdomain = "legacy";
        libri.gateway = {
          enable = true;
          subdomain = "si";
          aliases = lib.lists.singleton "core";
          tailnetOwner = "owner@tailnet.example";
        };
        libri.core.addons = {
          files = {
            enable = true;
            # Today's Libri's own store, shared until the cutover.
            environment.LIBRI_FILES_DIR = "/var/lib/libri/files";
          };
          lists = {
            enable = true;
            environment.LIBRI_LISTS_DIR = "/var/lib/libri-core/lists";
          };
          boards = {
            enable = true;
            environment.LIBRI_BOARDS_DIR = "/var/lib/libri-core/boards";
          };
          pages = {
            enable = true;
            environment = {
              LIBRI_PAGES_DIR = "/var/lib/libri-core/pages";
              LIBRI_PAGES_DATA_DIR = "/var/lib/libri-core/page-data";
            };
          };
          # The key proxy's sockets: credentials.nix. x_search on the xAI
          # login today's Libri keeps and renews; the add-on renews it under
          # the same lock file beside it.
          search = {
            enable = true;
            environment.LIBRI_XAI_CONNECTION = "/var/lib/libri/connections/xai.json";
          };
          # Grok Imagine on the same xAI login as x_search, into the files
          # add-on's folder, so each picture shows in Files and at its raw URL.
          image = {
            enable = true;
            environment = {
              LIBRI_IMAGE_DIR = "/var/lib/libri/files";
              LIBRI_XAI_CONNECTION = "/var/lib/libri/connections/xai.json";
            };
          };
          # On Water's own models, as today's Libri speaks and listens: no
          # key, no network.
          speech = {
            enable = true;
            provider = "local";
            environment = {
              LIBRI_SPEECH_DIR = "/var/lib/libri-core/speech";
              LIBRI_SPEECH_INPUT_DIR = "/var/lib/libri/files";
            };
          };
          # Sends wait on the person's approval through the core, on the
          # session's own LIBRI_SOCKET, LIBRI_TOKEN and LIBRI_SESSION. Its key
          # is a file the seat writes before enabling.
          mail = {
            enable = false;
            environment = {
              LIBRI_MAIL_JMAP_URL = "https://api.fastmail.com/jmap/session";
              LIBRI_MAIL_TOKEN_FILE = "/var/lib/libri-core/mail.token";
            };
          };
          layout = {
            enable = true;
            environment.LIBRI_LAYOUT_STATE = "/var/lib/libri-core/layout";
          };
          ui.enable = true;
          # Outbound only; each peer's URL and token are in the peers file,
          # written from today's Libri's pairings (peers.json), never in git.
          a2a = {
            enable = true;
            environment = {
              LIBRI_A2A_NAME = "Bridge";
              LIBRI_A2A_PEERS_FILE = "/var/lib/libri-core/a2a-peers.json";
            };
          };
        };
        systemd.services.libri-core.serviceConfig = {
          Slice = "work.slice";
          MemoryHigh = harnessMemory.high;
          MemoryMax = harnessMemory.maximum;
          MemorySwapMax = harnessMemory.swap;
        };
        # Inside Libri's cgroup: the daemon's memory is guaranteed; the
        # workers' processes slow past 44G and are killed past 48G; the
        # agents' browser stays under 4G. At 32G, some twenty agents
        # (0.4-1.8G each) with two Gradle builds filled it and the kernel
        # killed both builds and two agents (Nov 15). The workers' swap
        # takes the Claude Code heap their processes leave cold: at 48G
        # with 2G of swap, 19 of them at 2.0-2.3G each (most of it inactive)
        # filled the cgroup, the kernel was refused swap 591202 times, and
        # it killed five agents, a Kotlin daemon and the browser (Nov 15,
        # 16:15). 12G of swap costs at most 3.4G of RAM in zram and stays
        # inside the slice's 16G.
        libri.limits = {
          server = "memory.min=1G memory.low=1G";
          harness = "cpu.weight=20 io.weight=20 memory.high=${harnessMemory.high} memory.max=${harnessMemory.maximum} memory.swap.max=${harnessMemory.swap}";
          browser = "cpu.weight=20 memory.high=3G memory.max=4G memory.swap.max=512M memory.oom.group=1 pids.max=2048";
        };
        # Large cores are logged, not kept, and old ones go past 2G in all.
        systemd.coredump.settings.Coredump = {
          ProcessSizeMax = "1G";
          ExternalSizeMax = "1G";
          MaxUse = "2G";
        };

        boot.loader.timeout = 5;

        # Deploys read the NAS mirror, refreshed first, so GitHub being down
        # only means deploying the last commit it saw.
        switcharoo = {
          source = "/srv/storage/git/dycli/monix.git";
          refresh = "git-mirror@dycli-monix.service";
          mustRun = [
            "hippo.service"
            "libri.service"
            "suki.service"
            "nginx.service"
            "tuwunel.service"
          ];
        };

        home-manager.users.katara.wayland.windowManager.hyprland.extraConfig = lib.modules.mkAfter ''
          -- The ASPEED management output otherwise creates an unseen desktop.
          hl.monitor({ output = "VGA-1", disabled = true })
          hl.monitor({ output = "DP-1", mode = "preferred", position = "auto", scale = 1, vrr = 1 })
          -- Auto HDR switches the DP-1 signal on every fullscreen toggle; the
          -- monitor resyncs, blanking the picture and its audio for a second.
          hl.config({ render = { cm_auto_hdr = 0 } })
        '';

        # Steam and its games inherit CCD 3's six cores and their SMT siblings.
        programs.steam.package = pkgs.steam.override {
          extraProfile = ''
            ${lib.meta.getExe' pkgs.util-linux "taskset"} -pc 18-23,42-47 $$ >/dev/null || exit 1
          '';
        };

        programs.gamemode.enable = true;

        # EcoFlow RIVER 3 Plus over USB HID (usbhid-ups, 3746:ffff).
        ups.enable = true;

        # The e-reader cannot join the tailnet and pulls OPDS over the LAN.
        media.calibreWebLan = {
          interface = "enp209s0f0np0";
          subnet = "192.168.1.0/24";
        };

        # The wall frame cannot join the tailnet either. It sits on the
        # IoT VLAN, which OPNsense lets through to hob's port only.
        hob.lan = {
          interface = "enp209s0f0np0";
          subnet = "192.168.30.0/24";
        };

        # Advertised tailnet exit node; "server" enables the forwarding
        # sysctls. Devices opt in per network from the client.
        services.tailscale.useRoutingFeatures = "server";
        services.tailscale.extraSetFlags = lib.lists.singleton "--advertise-exit-node";

        # TPM-sealed key so the host boots headless; a passphrase slot remains
        # for recovery.
        disko.devices.disk.main = {
          device = "/dev/disk/by-id/nvme-Samsung_SSD_980_PRO_with_Heatsink_2TB_S6WRNS0T219958J";
          type = "disk";

          content.type = "gpt";

          content.partitions.boot = {
            priority = 100;
            size = "1G";
            type = "EF00";

            content = {
              type = "filesystem";
              format = "vfat";
              mountpoint = "/boot";
              mountOptions = [
                "fmask=0077"
                "dmask=0077"
              ];
            };
          };

          content.partitions.luks = {
            priority = 200;
            size = "100%";

            content = {
              type = "luks";
              name = "cryptroot";

              # Read at format time only; TPM enrollment replaces it.
              passwordFile = "/tmp/luks.key";

              settings = {
                allowDiscards = true;
                crypttabExtraOpts = lib.lists.singleton "tpm2-device=auto";
              };

              content = {
                type = "btrfs";

                # disko ignores mountOptions on the btrfs content level.
                subvolumes."@" = {
                  mountpoint = "/";
                  mountOptions = [
                    "noatime"
                    "compress=zstd"
                  ];
                };
                # The assistants' computers' disks (assistant-network.mod.nix).
                subvolumes."@agents" = {
                  mountpoint = "/var/lib/agents";
                  mountOptions = [
                    "noatime"
                    "compress=zstd"
                  ];
                };
                subvolumes."@models" = {
                  mountpoint = "/var/lib/models";
                  # Model weights do not compress.
                  mountOptions = lib.lists.singleton "noatime";
                };
              };
            };
          };
        };

        # Both installed OS disks use disko's default partition labels.
        fileSystems."/boot".device = lib.modules.mkForce "/dev/disk/by-uuid/019F-151C";
        boot.initrd.luks.devices.cryptroot.device =
          lib.modules.mkForce "/dev/disk/by-uuid/5063270c-0474-4da7-a772-ba2c2a4d8b23";

        system.stateVersion = "26.05";
      }
    )
  );
}
