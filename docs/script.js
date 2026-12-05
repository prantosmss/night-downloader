/* Night Downloader landing page: theme, mobile navigation, release metadata. */

(function () {
  "use strict";

  var root = document.documentElement;
  var storedTheme = null;
  var forcedTheme = null;

  try {
    storedTheme = localStorage.getItem("night-theme");
    forcedTheme = window.URLSearchParams
      ? new URLSearchParams(window.location.search).get("theme")
      : null;
  } catch (error) {
    storedTheme = null;
    forcedTheme = null;
  }

  function getStoredTheme() {
    try {
      var value = localStorage.getItem("night-theme");
      return value === "light" || value === "dark" ? value : null;
    } catch (error) {
      return null;
    }
  }

  function updateThemeColor() {
    var value = "";
    try {
      value = getComputedStyle(root).getPropertyValue("--night-bg").trim();
    } catch (error) {
      value = "";
    }
    if (!value) {
      return;
    }
    document.querySelectorAll('meta[name="theme-color"]').forEach(function (meta) {
      meta.setAttribute("content", value);
    });
  }

  function setTheme(theme, persist) {
    root.dataset.theme = theme;

    if (themeButton) {
      var next = theme === "dark" ? "light" : "dark";
      themeButton.setAttribute("aria-label", "Switch to " + next + " theme");
      themeButton.setAttribute("title", "Switch to " + next + " theme");
    }

    updateThemeColor();

    if (persist) {
      try {
        localStorage.setItem("night-theme", theme);
      } catch (error) {
        /* A blocked storage API should never break the page. */
      }
    }
  }

  var themeButton = document.querySelector(".theme-toggle");
  var systemLight = window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: light)")
    : null;

  setTheme(root.dataset.theme === "light" ? "light" : "dark", false);

  if (themeButton) {
    themeButton.addEventListener("click", function () {
      setTheme(root.dataset.theme === "light" ? "dark" : "light", true);
    });
  }

  if (systemLight) {
    var onSystemThemeChange = function (event) {
      if (!getStoredTheme() && !forcedTheme) {
        setTheme(event.matches ? "light" : "dark", false);
      }
    };
    if (systemLight.addEventListener) {
      systemLight.addEventListener("change", onSystemThemeChange);
    } else if (systemLight.addListener) {
      systemLight.addListener(onSystemThemeChange);
    }
  }

  /* ---------- Mobile navigation ---------- */

  var navToggle = document.querySelector(".nav-toggle");
  var mobileMenu = document.getElementById("mobile-menu");
  var desktopQuery = window.matchMedia
    ? window.matchMedia("(min-width: 901px)")
    : null;

  function setNav(open, returnFocus) {
    if (!navToggle || !mobileMenu) {
      return;
    }

    navToggle.setAttribute("aria-expanded", open ? "true" : "false");
    var label = navToggle.querySelector(".sr-only");
    if (label) {
      label.textContent = open ? "Close menu" : "Menu";
    }
    mobileMenu.classList.toggle("is-open", open);

    if (!open && returnFocus) {
      navToggle.focus();
    }
  }

  if (navToggle && mobileMenu) {
    navToggle.addEventListener("click", function () {
      setNav(navToggle.getAttribute("aria-expanded") !== "true", false);
    });

    mobileMenu.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () {
        setNav(false, false);
      });
    });

    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && mobileMenu.classList.contains("is-open")) {
        setNav(false, true);
      }
    });

    document.addEventListener("click", function (event) {
      if (
        mobileMenu.classList.contains("is-open") &&
        !mobileMenu.contains(event.target) &&
        !navToggle.contains(event.target)
      ) {
        setNav(false, false);
      }
    });

    if (desktopQuery) {
      var closeOnDesktop = function (event) {
        if (event.matches) {
          setNav(false, false);
        }
      };
      if (desktopQuery.addEventListener) {
        desktopQuery.addEventListener("change", closeOnDesktop);
      } else if (desktopQuery.addListener) {
        desktopQuery.addListener(closeOnDesktop);
      }
    }
  }

  /* ---------- Release metadata ---------- */

  var versionNodes = document.querySelectorAll("[data-latest-version]");

  function formatBytes(bytes) {
    var number = Number(bytes);
    if (!Number.isFinite(number) || number <= 0) {
      return "";
    }
    return (number / (1024 * 1024)).toFixed(1) + " MB";
  }

  function formatDate(iso) {
    var date = new Date(iso);
    if (Number.isNaN(date.getTime())) {
      return "";
    }
    return new Intl.DateTimeFormat("en-GB", {
      day: "numeric",
      month: "short",
      year: "numeric",
      timeZone: "UTC"
    }).format(date);
  }

  function validRelease(data) {
    return Boolean(
      data &&
        typeof data.version === "string" &&
        data.installer &&
        typeof data.installer.url === "string" &&
        typeof data.installer.sha256 === "string" &&
        data.portable &&
        typeof data.portable.url === "string"
    );
  }

  function setDownloadLinks(data) {
    document.querySelectorAll("[data-download]").forEach(function (link) {
      link.setAttribute("href", data.installer.url);
    });
    document.querySelectorAll("[data-portable]").forEach(function (link) {
      link.setAttribute("href", data.portable.url);
    });
  }

  function showRelease(data) {
    document.querySelectorAll("[data-latest-version]").forEach(function (node) {
      node.textContent = data.version;
    });

    document.querySelectorAll("[data-latest-size]").forEach(function (node) {
      node.textContent = data.installer.sizeLabel || formatBytes(data.installer.size) || "—";
    });

    var dateText = formatDate(data.publishedAt);
    document.querySelectorAll("[data-latest-date]").forEach(function (node) {
      node.textContent = dateText || "—";
      if (data.publishedAt) {
        node.setAttribute("datetime", data.publishedAt);
      }
    });

    document.querySelectorAll("[data-latest-checksum]").forEach(function (node) {
      node.textContent = /^[0-9a-f]{64}$/.test(data.installer.sha256)
        ? data.installer.sha256
        : "—";
    });

    if (typeof data.notesUrl === "string") {
      document.querySelectorAll("[data-latest-notes]").forEach(function (link) {
        link.setAttribute("href", data.notesUrl);
      });
    }

    setDownloadLinks(data);

    document.querySelectorAll("[data-latest-details]").forEach(function (node) {
      node.hidden = false;
    });
    document.querySelectorAll("[data-latest-fallback]").forEach(function (node) {
      node.hidden = true;
    });

    root.dataset.latest = "ready";
  }

  function loadRelease() {
    if (!versionNodes.length || !window.fetch) {
      root.dataset.latest = "fallback";
      return;
    }

    var controller = window.AbortController ? new AbortController() : null;
    var timer = window.setTimeout(function () {
      if (controller) {
        controller.abort();
      }
    }, 6000);

    fetch("latest.json", {
      cache: "no-cache",
      credentials: "same-origin",
      signal: controller ? controller.signal : undefined
    })
      .then(function (response) {
        if (!response.ok) {
          throw new Error("latest.json is unavailable");
        }
        return response.json();
      })
      .then(function (data) {
        window.clearTimeout(timer);
        if (!validRelease(data)) {
          throw new Error("latest.json is incomplete");
        }
        showRelease(data);
      })
      .catch(function () {
        window.clearTimeout(timer);
        root.dataset.latest = "fallback";
      });
  }

  loadRelease();

  /* ---------- Checksum copy ---------- */

  document.querySelectorAll("[data-copy-checksum]").forEach(function (button) {
    var defaultLabel = button.textContent;
    var resetTimer = null;

    function announce(message) {
      button.textContent = message;
      if (resetTimer) {
        window.clearTimeout(resetTimer);
      }
      resetTimer = window.setTimeout(function () {
        button.textContent = defaultLabel;
      }, 2200);
    }

    function fallbackCopy(text) {
      var field = document.createElement("textarea");
      field.value = text;
      field.setAttribute("readonly", "");
      field.style.position = "fixed";
      field.style.top = "-1000px";
      document.body.appendChild(field);
      field.select();
      var copied = false;
      try {
        copied = document.execCommand("copy");
      } catch (error) {
        copied = false;
      }
      document.body.removeChild(field);
      return copied;
    }

    button.addEventListener("click", function () {
      var node = document.querySelector("[data-latest-checksum]");
      var text = node ? node.textContent.trim() : "";
      if (!/^[0-9a-f]{64}$/.test(text)) {
        announce("Not ready");
        return;
      }

      function done(ok) {
        announce(ok ? "Copied" : "Press Ctrl+C");
      }

      if (navigator.clipboard && window.isSecureContext) {
        navigator.clipboard.writeText(text).then(
          function () {
            done(true);
          },
          function () {
            done(fallbackCopy(text));
          }
        );
      } else {
        done(fallbackCopy(text));
      }
    });
  });
}());
