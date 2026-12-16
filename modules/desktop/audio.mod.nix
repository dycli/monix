{ self, ... }:
{
  flake.nixosModules.desktop = self.nixosModules.audio;
  flake.nixosModules.audio =
    { lib, ... }:
    {
      security.rtkit.enable = true;

      services.pipewire = {
        enable = true;
        alsa.enable = true;
        alsa.support32Bit = true;
        pulse.enable = true;

        # Passive WebRTC AEC3 virtual nodes for full-duplex voice (Parasail).
        # Low session priority keeps default microphone and speaker selection unchanged.
        extraConfig.pipewire."99-echo-cancel"."context.modules" = lib.lists.singleton {
          name = "libpipewire-module-echo-cancel";
          args = {
            "library.name" = "aec/libspa-aec-webrtc";
            "capture.props" = {
              "node.name" = "parasail-aec-capture";
              "node.passive" = true;
            };
            "source.props" = {
              "node.name" = "parasail-aec-source";
              "node.description" = "Parasail AEC Source";
              "media.class" = "Audio/Source";
              "node.passive" = true;
              "priority.session" = 100;
            };
            "sink.props" = {
              "node.name" = "parasail-aec-sink";
              "node.description" = "Parasail AEC Sink";
              "media.class" = "Audio/Sink";
              "node.passive" = true;
              "priority.session" = 100;
            };
            "playback.props" = {
              "node.name" = "parasail-aec-playback";
              "node.passive" = true;
            };
          };
        };
      };
    };
}
