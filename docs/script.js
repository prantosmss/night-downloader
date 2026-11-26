/* NH Downloader landing page: theme, mobile nav, screenshot tabs, copy, reveal. */

(function () {
  "use strict";

  var root = document.documentElement;
  var reduceMotion = window.matchMedia
    ? window.matchMedia("(prefers-reduced-motion: reduce)")
    : null;

  /* ---------- Theme ---------- */

  var themeButton = document.querySelector(".theme-toggle");
  var systemLight = window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: light)")
    : null;

  function getStoredTheme() {
    try {
      var value = localStorage.getItem("nh-theme");
      return value === "light" || value === "dark" ? value : null;
    } catch (error) {
      return null;
    }
  }

  function setTheme(theme, persist) {
    root.dataset.theme = theme;
    if (themeButton) {
      var next = theme === "dark" ? "light" : "dark";
      themeButton.setAttribute("aria-label", "Switch to " + next + " theme");
      themeButton.setAttribute("title", "Switch to " + next + " theme");
    }
    if (persist) {
      try {
        localStorage.setItem("nh-theme", theme);
      } catch (error) {
        /* A blocked storage API should never break the page. */
      }
    }
  }

  if (themeButton) {
    setTheme(root.dataset.theme === "light" ? "light" : "dark", false);
    themeButton.addEventListener("click", function () {
      setTheme(root.dataset.theme === "dark" ? "light" : "dark", true);
    });
  }

  if (systemLight) {
    var onSystemThemeChange = function (event) {
      if (!getStoredTheme()) {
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
  var navPanel = document.getElementById("nav-panel");
  var desktopQuery = window.matchMedia
    ? window.matchMedia("(min-width: 901px)")
    : null;

  function setNav(open, returnFocus) {
    if (!navToggle || !navPanel) {
      return;
    }
    navToggle.setAttribute("aria-expanded", open ? "true" : "false");
    var label = navToggle.querySelector(".sr-only");
    if (label) {
      label.textContent = open ? "Close menu" : "Menu";
    }
    navPanel.classList.toggle("is-open", open);
    if (!open && returnFocus) {
      navToggle.focus();
    }
  }

  if (navToggle && navPanel) {
    navToggle.addEventListener("click", function () {
      var open = navToggle.getAttribute("aria-expanded") !== "true";
      setNav(open, false);
    });

    navPanel.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () {
        setNav(false, false);
      });
    });

    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && navPanel.classList.contains("is-open")) {
        setNav(false, true);
      }
    });

    document.addEventListener("click", function (event) {
      if (
        navPanel.classList.contains("is-open") &&
        !navPanel.contains(event.target) &&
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

  /* ---------- Screenshot tabs ---------- */

  var tabList = document.querySelector('[role="tablist"]');
  if (tabList) {
    var tabs = Array.prototype.slice.call(tabList.querySelectorAll('[role="tab"]'));

    var selectTab = function (tab, focusTab) {
      tabs.forEach(function (item) {
        var selected = item === tab;
        item.setAttribute("aria-selected", selected ? "true" : "false");
        item.tabIndex = selected ? 0 : -1;
        var panel = document.getElementById(item.getAttribute("aria-controls"));
        if (panel) {
          panel.hidden = !selected;
        }
      });
      if (focusTab) {
        tab.focus();
        if (tab.scrollIntoView) {
          tab.scrollIntoView({ block: "nearest", inline: "nearest" });
        }
      }
    };

    tabs.forEach(function (tab, index) {
      tab.addEventListener("click", function () {
        selectTab(tab, false);
      });

      tab.addEventListener("keydown", function (event) {
        var target = null;
        if (event.key === "ArrowRight") {
          target = tabs[(index + 1) % tabs.length];
        } else if (event.key === "ArrowLeft") {
          target = tabs[(index - 1 + tabs.length) % tabs.length];
        } else if (event.key === "Home") {
          target = tabs[0];
        } else if (event.key === "End") {
          target = tabs[tabs.length - 1];
        }
        if (target) {
          event.preventDefault();
          selectTab(target, true);
        }
      });
    });
  }

  /* ---------- Copy to clipboard ---------- */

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

  function selectCode(node) {
    var selection = window.getSelection ? window.getSelection() : null;
    if (!selection) {
      return false;
    }
    var range = document.createRange();
    range.selectNodeContents(node);
    selection.removeAllRanges();
    selection.addRange(range);
    return true;
  }

  document.querySelectorAll("[data-copy-target]").forEach(function (button) {
    var defaultLabel = button.textContent;
    var resetTimer = null;
    button.setAttribute("aria-live", "polite");

    button.addEventListener("click", function () {
      var target = document.getElementById(button.getAttribute("data-copy-target"));
      if (!target) {
        return;
      }
      var text = target.innerText.replace(/\n\n/g, "\n");
      var done = function (message) {
        button.textContent = message;
        if (resetTimer) {
          clearTimeout(resetTimer);
        }
        resetTimer = setTimeout(function () {
          button.textContent = defaultLabel;
        }, 2200);
      };

      var finish = function () {
        if (fallbackCopy(text)) {
          done("Copied");
        } else if (selectCode(target)) {
          done("Press Ctrl+C");
        } else {
          done("Copy failed");
        }
      };

      if (navigator.clipboard && window.isSecureContext) {
        navigator.clipboard.writeText(text).then(function () {
          done("Copied");
        }, finish);
      } else {
        finish();
      }
    });
  });

  /* ---------- Reveal on scroll ---------- */

  var revealItems = Array.prototype.slice.call(document.querySelectorAll("[data-reveal]"));

  function revealAll() {
    revealItems.forEach(function (item) {
      item.classList.add("is-visible");
    });
  }

  if (revealItems.length) {
    if (reduceMotion && reduceMotion.matches) {
      revealAll();
    } else if ("IntersectionObserver" in window) {
      root.classList.add("has-motion");
      var observer = new IntersectionObserver(
        function (entries) {
          entries.forEach(function (entry) {
            if (entry.isIntersecting) {
              entry.target.classList.add("is-visible");
              observer.unobserve(entry.target);
            }
          });
        },
        { rootMargin: "0px 0px -8% 0px", threshold: 0.08 }
      );
      revealItems.forEach(function (item) {
        observer.observe(item);
      });
    } else {
      revealAll();
    }

    if (reduceMotion) {
      var onMotionChange = function (event) {
        if (event.matches) {
          root.classList.remove("has-motion");
          revealAll();
        }
      };
      if (reduceMotion.addEventListener) {
        reduceMotion.addEventListener("change", onMotionChange);
      } else if (reduceMotion.addListener) {
        reduceMotion.addListener(onMotionChange);
      }
    }
  }
}());
