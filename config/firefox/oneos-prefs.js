// OneOS defaults: native Wayland, VA-API hardware decode (graceful fallback on old GPUs),
// and reduced RAM/disk footprint for weak & legacy hardware.
pref("media.ffmpeg.vaapi.enabled", true);
pref("media.hardware-video-decoding.enabled", true);
pref("widget.dmabuf.force-enabled", false);
pref("dom.ipc.processCount", 4);
pref("browser.sessionhistory.max_total_viewers", 2);
pref("browser.cache.disk.smart_size.enabled", false);
pref("browser.cache.disk.capacity", 262144);
pref("network.prefetch-next", false);
pref("network.dns.disablePrefetch", true);
pref("toolkit.telemetry.enabled", false);
pref("toolkit.telemetry.unified", false);
pref("datareporting.healthreport.uploadEnabled", false);
pref("browser.tabs.inTitlebar", 0);
