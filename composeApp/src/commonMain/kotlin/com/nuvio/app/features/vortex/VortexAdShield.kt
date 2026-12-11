package com.nuvio.app.features.vortex

/**
 * Vortex ad and redirect shield, shared by every platform's embed player and sniffer.
 * Ported from the Vortex Android app.
 */
object VortexAdShield {

    // Known ad networks, pop-under domains, tracking scripts, and malicious redirects
    val AD_DOMAINS = listOf(
        "doubleclick.net",
        "googleads.g.doubleclick.net",
        "adservice.google.com",
        "pagead2.googlesyndication.com",
        "adsterra.com",
        "popads.net",
        "popcash.net",
        "propellerads.com",
        "monetag.com",
        "exoclick.com",
        "adkeeper.co.uk",
        "adkeeper.com",
        "yandex.ru/ads",
        "counter.yadro.ru",
        "histats.com",
        "onclickpredictiv.com",
        "onclickmega.com",
        "syndication.exoclick.com",
        "zeroredirect.com",
        "betting",
        "casino",
        "1xbet",
        "mostbet",
        "parimatch",
        "whomeptoo.com",
        "ouo.io",
        "shorte.st",
        "adnxs.com",
        "criteo.com",
        "taboola.com",
        "outbrain.com",
        "mgid.com",
        "revcontent.com",
        "trafficjunky.net",
        "tsyndicate.com",
        "clarium.global",
        "coinhive.com",
        "coin-hive.com",
        "crypto-loot.com",
        "juicyads.com",
        "ad-maven.com",
        "hilltopads.net",
        "clickadu.com",
        "adcash.com",
        "inpagepush.com",
        "pushame.com",
        "propu.sh",
        "pushwelcome.com",
        "vdo.ai",
    )

    // Keywords in URLs that indicate ad scripts, tracking beacons, or popup triggers
    private val AD_KEYWORDS = listOf(
        "/ads.js",
        "/advert",
        "/popunder",
        "/popup.js",
        "/track.js",
        "/analytics.js",
        "/vast.xml",
        "banner_id=",
        "ad_type=",
        "click_id=",
        "campaign_id=",
        "traffic_type=",
        "affiliate_id=",
        "/counter.js",
        "/beacon.js",
    )

    // Allowed streaming domains for the verified video servers
    private val ALLOWED_STREAM_HOSTS = listOf(
        "vaplayer.ru",
        "videasy.net",
        "player.videasy.net",
        "nhdapi.com",
        "tmdb.org",
        "image.tmdb.org",
        "nxsha.space",
        "modiplay.xyz",
        "primesrc.me",
        "ythd.org",
        "vixsrc.to",
        "vidcore.io",
        "vidrock.net",
        "stellarconductornexus.com",
        "vsembed.com",
        "vsembed.me",
        "vsembed.ru",
        "vidrift.net",
        "morencius.com",
        "hanerix.com",
        "streamhg.com",
        "earnvids.com",
        "vidara.to",
        "filesunny.com",
    )

    fun isAdUrl(url: String): Boolean {
        val lowerUrl = url.lowercase()
        for (keyword in AD_KEYWORDS) {
            if (lowerUrl.contains(keyword)) return true
        }
        try {
            val host = hostOf(url) ?: return false
            for (adDomain in AD_DOMAINS) {
                if (host == adDomain || host.endsWith(".$adDomain") || host.contains(adDomain)) {
                    return true
                }
            }
        } catch (_: Exception) {
            return false
        }
        return false
    }

    fun shouldBlockSubframeNavigation(targetUrl: String): Boolean {
        val lower = targetUrl.lowercase()
        if (!lower.startsWith("http://") && !lower.startsWith("https://")) return true
        if (lower.contains("play.google.com/store") || lower.contains("market.android.com")) return true
        return isAdUrl(targetUrl)
    }

    fun shouldBlockNavigation(targetUrl: String, currentEmbedHost: String?): Boolean {
        val lower = targetUrl.lowercase()
        if (!lower.startsWith("http://") && !lower.startsWith("https://")) {
            return true
        }
        if (lower.contains("play.google.com/store") || lower.contains("market.android.com")) {
            return true
        }
        if (isAdUrl(targetUrl)) {
            return true
        }
        return try {
            val targetHost = hostOf(targetUrl) ?: return true
            if (currentEmbedHost != null && (targetHost == currentEmbedHost || targetHost.endsWith(".$currentEmbedHost"))) {
                return false
            }
            for (allowedHost in ALLOWED_STREAM_HOSTS) {
                if (targetHost == allowedHost || targetHost.endsWith(".$allowedHost")) {
                    return false
                }
            }
            true
        } catch (_: Exception) {
            true
        }
    }

    const val ANTI_REDIRECT_JS = """
        (function() {
            try {
                window.open = function(url, target, features) {
                    return null;
                };
                window.alert = function() { return true; };
                window.confirm = function() { return true; };
                window.prompt = function() { return null; };
                function sanitizeLinks() {
                    var links = document.querySelectorAll('a[target="_blank"]');
                    for (var i = 0; i < links.length; i++) {
                        links[i].removeAttribute('target');
                    }
                }
                function removeInvisibleOverlays() {
                    var allElements = document.querySelectorAll('div, a, span');
                    for (var i = 0; i < allElements.length; i++) {
                        var el = allElements[i];
                        var style = window.getComputedStyle(el);
                        if (style && style.position === 'fixed' && style.zIndex > 1000 && (style.opacity === '0' || style.backgroundColor === 'transparent')) {
                            var rect = el.getBoundingClientRect();
                            if (rect.width >= window.innerWidth * 0.8 && rect.height >= window.innerHeight * 0.8) {
                                el.remove();
                            }
                        }
                    }
                }
                var meta = document.querySelector('meta[name="viewport"]');
                if (!meta) {
                    meta = document.createElement('meta');
                    meta.name = 'viewport';
                    if (document.head) document.head.appendChild(meta);
                }
                if (meta) {
                    meta.content = 'width=device-width, initial-scale=1.0, maximum-scale=1.0, user-scalable=no';
                }
                var style = document.getElementById('vortex-embed-style');
                if (!style && document.head) {
                    style = document.createElement('style');
                    style.id = 'vortex-embed-style';
                    style.innerHTML = `
                        html, body {
                            width: 100% !important;
                            height: 100% !important;
                            margin: 0 !important;
                            padding: 0 !important;
                            overflow: hidden !important;
                            background-color: #000000 !important;
                        }
                        iframe, video, embed, object, #player, .player, .artplayer, .jwplayer, .vjs-tech {
                            width: 100% !important;
                            height: 100% !important;
                            max-width: 100vw !important;
                            max-height: 100vh !important;
                            border: 0 !important;
                            object-fit: contain !important;
                        }
                        @media (max-height: 360px), (max-width: 480px) {
                            .jw-controlbar, .art-controls, .vjs-control-bar {
                                transform: scale(0.85);
                                transform-origin: bottom center;
                            }
                        }
                    `;
                    document.head.appendChild(style);
                }
                try {
                    Object.defineProperty(document, 'hidden', { get: function() { return false; }, configurable: true });
                    Object.defineProperty(document, 'visibilityState', { get: function() { return 'visible'; }, configurable: true });
                } catch(e) {}
                if (document.readyState === 'loading') {
                    document.addEventListener('DOMContentLoaded', function() {
                        sanitizeLinks();
                        setTimeout(removeInvisibleOverlays, 1000);
                    });
                } else {
                    sanitizeLinks();
                    setTimeout(removeInvisibleOverlays, 1000);
                }
            } catch(e) {}
        })();
    """

    fun buildPipAdjustmentJs(isInPip: Boolean): String = """
        (function() {
            try {
                var inPip = $isInPip;
                var style = document.getElementById('vortex-pip-style');
                if (inPip) {
                    if (!style && document.head) {
                        style = document.createElement('style');
                        style.id = 'vortex-pip-style';
                        style.innerHTML = `
                            html, body {
                                width: 100vw !important;
                                height: 100vh !important;
                                margin: 0 !important;
                                padding: 0 !important;
                                overflow: hidden !important;
                                background: #000000 !important;
                            }
                            .top-bar, #topBar, .title-bar, #titleBar, .title-text,
                            header, nav, [class*="header"], [class*="title-bar"],
                            [class*="top-bar"], [class*="watermark"], [class*="branding"],
                            .server-btn-wrap, .server-dropdown, #serverToggle,
                            [class*="badge"], [class*="logo"], [class*="back-btn"] {
                                display: none !important;
                                visibility: hidden !important;
                                opacity: 0 !important;
                                pointer-events: none !important;
                            }
                            video, iframe, embed, object, #player, .player, #playerContainer, .player-container, #playerFrame, .artplayer, .jwplayer, .vjs-tech, [class*="player"] {
                                position: fixed !important;
                                top: 0 !important;
                                left: 0 !important;
                                width: 100vw !important;
                                height: 100vh !important;
                                max-width: 100vw !important;
                                max-height: 100vh !important;
                                margin: 0 !important;
                                padding: 0 !important;
                                border: none !important;
                                object-fit: contain !important;
                                z-index: 99999 !important;
                                background: #000000 !important;
                            }
                            .jw-controlbar, .art-controls, .vjs-control-bar {
                                opacity: 0.8 !important;
                            }
                        `;
                        document.head.appendChild(style);
                    }
                    var videos = document.querySelectorAll('video');
                    videos.forEach(function(v) {
                        if (v.paused) {
                            v.play().catch(function(){});
                        }
                    });
                    var playButtons = document.querySelectorAll('[class*="play" i], button[aria-label*="play" i], .jw-display-icon-container, .vjs-big-play-button');
                    playButtons.forEach(function(btn) {
                        try { btn.click(); } catch(e){}
                    });
                } else {
                    if (style) {
                        style.remove();
                    }
                }
            } catch(e) {}
        })();
    """.trimIndent()

    fun hostOf(url: String): String? {
        val afterScheme = url.substringAfter("://", missingDelimiterValue = "")
        if (afterScheme.isEmpty()) return null
        val authority = afterScheme.substringBefore('/').substringBefore('?').substringBefore('#')
        val host = authority.substringAfterLast('@').substringBefore(':').lowercase()
        return host.takeIf { it.isNotBlank() }
    }
}
