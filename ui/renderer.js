(function () {
  var $ = function (s) { return document.querySelector(s); };
  var api = window.discordVideo;

  // Tick strip: one motif for drop zone, trim timeline and result.
  function tickLevels(count) {
    var levels = [];
    for (var i = 0; i < count; i++) {
      levels.push(30 + 70 * Math.abs(Math.sin(i * 1.7) * Math.cos(i * .55)));
    }
    return levels;
  }
  function fillTicks(el, levels) {
    el.innerHTML = '';
    for (var i = 0; i < levels.length; i++) {
      var t = document.createElement('i');
      t.style.height = levels[i] + '%';
      el.appendChild(t);
    }
    return el.children;
  }
  var STRIP_N = 72, TIMELINE_N = 64;
  var stripTicks = fillTicks($('#strip'), tickLevels(STRIP_N));
  var tlLevels = tickLevels(TIMELINE_N);
  fillTicks($('#tl-ticks-base'), tlLevels);
  var tlOkWrap = $('#tl-ticks-ok');
  fillTicks(tlOkWrap, tlLevels);

  // Time and size formatting.
  function clock(seconds) {
    if (seconds == null || !isFinite(seconds) || seconds < 0) return '0:00.0';
    var tenths = Math.round(seconds * 10);
    var s = Math.floor(tenths / 10) % 60;
    var m = Math.floor(tenths / 600) % 60;
    var h = Math.floor(tenths / 36000);
    var tail = String(s).padStart(2, '0') + '.' + (tenths % 10);
    return h > 0 ? h + ':' + String(m).padStart(2, '0') + ':' + tail : m + ':' + tail;
  }
  function tc(seconds) {
    if (seconds == null || !isFinite(seconds) || seconds < 0) return '0:00.00';
    var cents = Math.round(seconds * 100);
    var s = Math.floor(cents / 100) % 60;
    var m = Math.floor(cents / 6000) % 60;
    var h = Math.floor(cents / 360000);
    var tail = String(s).padStart(2, '0') + '.' + String(cents % 100).padStart(2, '0');
    return h > 0 ? h + ':' + String(m).padStart(2, '0') + ':' + tail : m + ':' + tail;
  }
  // Parse "12.5", "0:12.5", "1:02.25" or "1:02:03" into seconds.
  function parseTime(text) {
    var cleaned = String(text || '').trim().replace(',', '.');
    if (!cleaned) return null;
    if (cleaned.indexOf(':') < 0) {
      var bare = Number(cleaned);
      return isFinite(bare) && bare >= 0 ? bare : null;
    }
    var parts = cleaned.split(':');
    if (parts.length < 2 || parts.length > 3) return null;
    var total = 0;
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i].trim();
      if (part === '') return null;
      var value = Number(part);
      if (!isFinite(value) || value < 0) return null;
      var last = i === parts.length - 1;
      if (!last && (Math.floor(value) !== value || value >= 60)) return null;
      if (last && parts.length > 1 && value >= 60) return null;
      total = total * 60 + value;
    }
    return total;
  }
  function mb(bytes) { return (bytes / 1e6).toFixed(2) + ' MB'; }
  function filesize(n) {
    if (!n) return '';
    if (n >= 1e9) return (n / 1e9).toFixed(2) + ' GB';
    if (n >= 1e6) return (n / 1e6).toFixed(1) + ' MB';
    return Math.max(1, Math.round(n / 1e3)) + ' KB';
  }
  function base(v) { return String(v || '').split(/[\\/]/).pop(); }
  function stem(name) { return String(name || '').replace(/\.[^.]+$/, ''); }
  function num(value, fallback) {
    return typeof value === 'number' && isFinite(value) ? value : fallback;
  }

  var home = $('#home'), resultPage = $('#result');
  var form = $('#shrink-form');
  var zone = $('#zone'), picker = $('#file'), pathInput = $('#video_path'), go = $('#go');
  var note = $('#note'), cancelBtn = $('#cancel');
  var homePreview = $('#home-preview'), homeVideo = $('#home-video');
  var resPreview = $('#res-preview-wrap'), resVideo = $('#res-video');
  var editor = $('#trim-editor'), timeline = $('#timeline');
  var handleStart = $('#handle-start'), handleEnd = $('#handle-end');
  var startInput = $('#start-time'), endInput = $('#end-time');
  var sel = $('#tl-sel'), dimLeft = $('#tl-dim-left'), dimRight = $('#tl-dim-right');
  var playhead = $('#tl-playhead');
  var stepsEl = $('#steps');
  var calm = matchMedia('(prefers-reduced-motion: reduce)').matches;

  var state = {
    path: '',
    info: null,
    start: 0,
    end: 0,
    duration: 0,
    inspecting: false,
    working: false,
    seq: 0,
    previewSeq: 0,
    previewTimer: 0,
    drag: null,
    progress: 0
  };

  function error(msg) {
    note.textContent = msg || '';
    note.hidden = !msg;
  }

  // ---- previews -----------------------------------------------------------

  function clearHomePreview() {
    state.previewSeq++;
    homePreview.hidden = true;
    homeVideo.pause();
    homeVideo.removeAttribute('src');
    homeVideo.load();
  }
  function loadHomePreview(target) {
    clearHomePreview();
    if (!target || !api || !api.preview) return;
    var seq = ++state.previewSeq;
    api.preview(target).then(function (url) {
      if (seq !== state.previewSeq) return;
      homeVideo.src = url;
      homeVideo.load();
      homePreview.hidden = false;
    }).catch(function () {
      if (seq !== state.previewSeq) return;
      homePreview.hidden = true;
    });
  }
  function clearResultPreview() {
    resPreview.hidden = true;
    resVideo.pause();
    resVideo.removeAttribute('src');
    resVideo.load();
  }
  // Preload="metadata" stops at the header; seeking slightly in makes the
  // browser fetch and paint a real frame so the preview is not a black box.
  function showFirstFrame(video) {
    video.addEventListener('loadedmetadata', function () {
      if (video.currentTime !== 0 || !isFinite(video.duration) || video.duration <= 0.15) return;
      try { video.currentTime = Math.min(0.1, video.duration / 2); } catch (e) { /* metadata only */ }
    });
  }
  showFirstFrame(resVideo);

  homeVideo.addEventListener('loadedmetadata', function () {
    if (state.info) {
      try { homeVideo.currentTime = state.start; } catch (e) { /* metadata only */ }
    }
  });
  homeVideo.addEventListener('timeupdate', function () {
    if (!state.info || state.working) return;
    var t = homeVideo.currentTime;
    if (!homeVideo.paused) {
      if (t >= state.end - 0.02) {
        homeVideo.pause();
        homeVideo.currentTime = state.start;
        t = state.start;
      } else if (t < state.start - 0.05) {
        homeVideo.currentTime = state.start;
        t = state.start;
      }
    }
    drawPlayhead(t);
  });
  homeVideo.addEventListener('seeked', function () {
    if (state.info && !state.working) drawPlayhead(homeVideo.currentTime);
  });
  function drawPlayhead(time) {
    if (!state.duration) { playhead.style.left = '0%'; return; }
    var pct = Math.max(0, Math.min(100, (time / state.duration) * 100));
    playhead.style.left = pct + '%';
  }

  // ---- file selection -----------------------------------------------------

  function setBusy(working) {
    state.working = working;
    timeline.style.pointerEvents = working ? 'none' : '';
    editor.classList.toggle('locked', working);
    startInput.disabled = working;
    endInput.disabled = working;
    pathInput.disabled = working;
  }

  function resetInfo() {
    state.info = null;
    state.start = 0;
    state.end = 0;
    state.duration = 0;
    editor.hidden = true;
    homePreview.hidden = true;
    go.disabled = true;
    handleStart.style.left = '0%';
    handleEnd.style.left = '100%';
    sel.style.left = '0%';
    sel.style.width = '100%';
    dimLeft.style.width = '0%';
    dimRight.style.left = '100%';
    dimRight.style.width = '0%';
    tlOkWrap.style.clipPath = 'inset(0 100% 0 0)';
    playhead.style.left = '0%';
    homeVideo.pause();
    homeVideo.removeAttribute('src');
    homeVideo.load();
  }

  function showPathState(p, sizeBytes) {
    state.path = p || '';
    resetInfo();
    error('');
    if (!state.path) {
      zone.dataset.state = 'idle';
      home.dataset.state = 'idle';
      $('#name').textContent = '';
      return;
    }
    var name = base(state.path);
    zone.dataset.state = 'ready';
    home.dataset.state = 'ready';
    $('#name').textContent = name;
    $('#out').textContent = stem(name) + '.discord.mp4';
    $('#meta').textContent = sizeBytes ? filesize(sizeBytes) : 'Reading video info…';
    loadHomePreview(state.path);
    inspectPath(state.path);
  }

  function selectPath(raw, sizeBytes) {
    if (state.working) return;
    var p = String(raw || '').trim().replace(/^["']|["']$/g, '');
    pathInput.value = p;
    showPathState(p, sizeBytes);
  }

  function inspectPath(target) {
    var seq = ++state.seq;
    state.inspecting = true;
    go.disabled = true;
    if (!api || !api.inspect) {
      $('#meta').textContent = 'Open the desktop app to inspect and shrink this video.';
      return;
    }
    api.inspect(target).then(function (info) {
      if (seq !== state.seq) return;
      state.inspecting = false;
      if (!info || !info.duration_seconds || info.duration_seconds < (info.min_trim_seconds || 0.1)) {
        $('#meta').textContent = 'Could not read a usable video from this file.';
        error('This file does not contain a video track long enough to shrink.');
        return;
      }
      state.info = info;
      state.duration = num(info.duration_seconds, 0);
      state.start = 0;
      state.end = state.duration;
      state.drag = null;
      var audio = info.has_audio
        ? (info.audio_codec || 'audio') + (info.audio_channels ? ' ' + info.audio_channels + 'ch' : '')
        : 'no audio';
      $('#meta').textContent =
        filesize(info.size_bytes) + ' · ' + clock(info.duration_seconds) + ' · ' +
        info.width + '×' + info.height + ' · ' + (Math.round(num(info.fps, 0) * 100) / 100) + ' fps · ' + audio;
      startInput.value = tc(0);
      endInput.value = tc(state.duration);
      editor.hidden = false;
      go.disabled = false;
      error('');
      syncTimeline(true);
    }).catch(function (err) {
      if (seq !== state.seq) return;
      state.inspecting = false;
      $('#meta').textContent = 'Could not read this video.';
      error(String(err && err.message ? err.message : err));
    });
  }

  // ---- trim editor --------------------------------------------------------

  function minTrim() {
    return state.info && state.info.min_trim_seconds ? state.info.min_trim_seconds : 0.1;
  }
  function clampRange(start, end) {
    var d = state.duration, min = minTrim();
    if (start < 0) start = 0;
    if (end > d) end = d;
    if (end - start < min) {
      // Push the other edge just enough to keep the minimum duration.
      if (start + min <= d) end = start + min;
      else { end = d; start = Math.max(0, d - min); }
    }
    return [start, end];
  }
  function syncTimeline(seek) {
    var d = state.duration || 1;
    var sp = Math.max(0, Math.min(100, (state.start / d) * 100));
    var ep = Math.max(0, Math.min(100, (state.end / d) * 100));
    handleStart.style.left = sp + '%';
    handleEnd.style.left = ep + '%';
    sel.style.left = sp + '%';
    sel.style.width = Math.max(0, ep - sp) + '%';
    dimLeft.style.width = sp + '%';
    dimRight.style.left = ep + '%';
    dimRight.style.width = Math.max(0, 100 - ep) + '%';
    tlOkWrap.style.clipPath = 'inset(0 ' + (100 - ep) + '% 0 ' + sp + '%)';
    startInput.value = tc(state.start);
    endInput.value = tc(state.end);
    $('#keep-duration').textContent = clock(state.end - state.start);
    $('#tl-total').textContent = clock(state.duration);
    $('#tl-mid').textContent = clock(state.duration / 2);
    if (seek && state.info) {
      try { homeVideo.currentTime = state.start; } catch (e) { /* metadata only */ }
      drawPlayhead(state.start);
    }
  }
  function setRange(start, end, seek) {
    var pair = clampRange(start, end);
    state.start = pair[0];
    state.end = pair[1];
    syncTimeline(seek);
  }
  function timeAtClientX(clientX) {
    var rect = timeline.getBoundingClientRect();
    var pct = rect.width > 0 ? (clientX - rect.left) / rect.width : 0;
    pct = Math.max(0, Math.min(1, pct));
    return pct * state.duration;
  }

  handleStart.addEventListener('pointerdown', function (e) {
    if (state.working || !state.info) return;
    e.preventDefault();
    state.drag = 'start';
    try { handleStart.setPointerCapture(e.pointerId); } catch (err) { /* older engines */ }
  });
  handleEnd.addEventListener('pointerdown', function (e) {
    if (state.working || !state.info) return;
    e.preventDefault();
    state.drag = 'end';
    try { handleEnd.setPointerCapture(e.pointerId); } catch (err) { /* older engines */ }
  });
  function onDragMove(e) {
    if (!state.drag || !state.info) return;
    var t = timeAtClientX(e.clientX);
    if (state.drag === 'start') setRange(t, state.end, false);
    else setRange(state.start, t, false);
    var seekTo = state.drag === 'start' ? state.start : Math.max(state.start, state.end - 0.04);
    try { homeVideo.currentTime = seekTo; } catch (err) { /* metadata only */ }
    drawPlayhead(seekTo);
  }
  function onDragEnd(e) {
    if (!state.drag) return;
    var which = state.drag;
    state.drag = null;
    try {
      if (which === 'start') handleStart.releasePointerCapture(e.pointerId);
      else handleEnd.releasePointerCapture(e.pointerId);
    } catch (err) { /* older engines */ }
    syncTimeline(false);
  }
  handleStart.addEventListener('pointermove', onDragMove);
  handleEnd.addEventListener('pointermove', onDragMove);
  handleStart.addEventListener('pointerup', onDragEnd);
  handleEnd.addEventListener('pointerup', onDragEnd);
  handleStart.addEventListener('pointercancel', onDragEnd);
  handleEnd.addEventListener('pointercancel', onDragEnd);

  function nudgeHandle(which, e) {
    if (state.working || !state.info) return;
    var step = e.shiftKey ? 1.0 : (e.altKey ? 0.01 : 0.1);
    var delta = e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -step
      : (e.key === 'ArrowRight' || e.key === 'ArrowUp' ? step : 0);
    if (!delta) return;
    e.preventDefault();
    if (which === 'start') setRange(state.start + delta, state.end, true);
    else setRange(state.start, state.end + delta, false);
  }
  handleStart.addEventListener('keydown', function (e) { nudgeHandle('start', e); });
  handleEnd.addEventListener('keydown', function (e) { nudgeHandle('end', e); });

  timeline.addEventListener('pointerdown', function (e) {
    if (state.working || !state.info) return;
    if (e.target === handleStart || e.target === handleEnd) return;
    var t = timeAtClientX(e.clientX);
    try { homeVideo.currentTime = t; } catch (err) { /* metadata only */ }
    drawPlayhead(t);
  });

  function onTimeInput(which) {
    if (state.working || !state.info) return;
    var input = which === 'start' ? startInput : endInput;
    var parsed = parseTime(input.value);
    if (parsed == null) {
      input.classList.add('bad');
      return;
    }
    input.classList.remove('bad');
    if (which === 'start') {
      if (parsed > state.end - minTrim()) parsed = Math.max(0, state.end - minTrim());
      setRange(parsed, state.end, true);
    } else {
      if (parsed < state.start + minTrim()) parsed = Math.min(state.duration, state.start + minTrim());
      setRange(state.start, parsed, false);
    }
  }
  startInput.addEventListener('change', function () { onTimeInput('start'); });
  endInput.addEventListener('change', function () { onTimeInput('end'); });
  startInput.addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); onTimeInput('start'); startInput.blur(); }
  });
  endInput.addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); onTimeInput('end'); endInput.blur(); }
  });
  [startInput, endInput].forEach(function (input) {
    input.addEventListener('input', function () { input.classList.remove('bad'); });
  });

  // ---- file input / drag & drop -------------------------------------------

  function pickFile() {
    if (api && api.pickVideo) {
      api.pickVideo().then(function (p) { if (p) selectPath(p); }).catch(function (err) {
        error(String(err && err.message ? err.message : err));
      });
      return;
    }
    picker.click();
  }
  $('#browse').addEventListener('click', function (e) { e.stopPropagation(); pickFile(); });
  zone.addEventListener('click', function (e) {
    if (zone.dataset.state === 'idle' && !e.target.closest('button')) pickFile();
  });
  picker.addEventListener('change', function () {
    var f = picker.files && picker.files[0];
    if (!f) return;
    error('Use the desktop app to pick a file. In a browser, paste its full path instead.');
    picker.value = '';
  });

  var pathTimer = 0;
  pathInput.addEventListener('input', function () {
    if (state.working) return;
    clearTimeout(pathTimer);
    var value = pathInput.value.trim();
    resetInfo();
    error('');
    if (!value) {
      zone.dataset.state = 'idle';
      home.dataset.state = 'idle';
      state.path = '';
      return;
    }
    zone.dataset.state = 'ready';
    home.dataset.state = 'ready';
    $('#name').textContent = base(value);
    $('#out').textContent = stem(base(value)) + '.discord.mp4';
    $('#meta').textContent = 'Reading video info…';
    pathTimer = setTimeout(function () { showPathState(value); }, 350);
  });
  pathInput.addEventListener('keydown', function (e) {
    if (e.key === 'Enter') {
      e.preventDefault();
      clearTimeout(pathTimer);
      showPathState(pathInput.value.trim());
    }
  });
  $('#clear').addEventListener('click', function () {
    if (state.working) return;
    clearTimeout(pathTimer);
    pathInput.value = '';
    showPathState('');
  });

  // Native drop from the Rust host.
  window.setVideoPath = function (p, sizeBytes) {
    delete zone.dataset.over;
    if (state.working) return;
    selectPath(p, typeof sizeBytes === 'number' && sizeBytes > 0 ? sizeBytes : 0);
  };
  window.__discordVideoDrag = function (over) {
    if (over) {
      if (zone.dataset.state !== 'working') zone.dataset.over = '';
    } else {
      delete zone.dataset.over;
    }
  };
  // HTML5 drag & drop (browser preview).
  ['dragenter', 'dragover'].forEach(function (t) {
    addEventListener(t, function (e) {
      e.preventDefault();
      if (zone.dataset.state !== 'working') zone.dataset.over = '';
    });
  });
  addEventListener('dragleave', function (e) { if (!e.relatedTarget) delete zone.dataset.over; });
  addEventListener('drop', function (e) {
    e.preventDefault();
    delete zone.dataset.over;
    if (state.working) return;
    var f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
    if (f) error('Use the desktop app to drop files. Or paste the full path below.');
  });

  // ---- progress & run -----------------------------------------------------

  function paintStrip(percent) {
    var n = stripTicks.length;
    var cut = Math.max(0, Math.min(n, Math.round(n * (percent || 0) / 100)));
    for (var i = 0; i < n; i++) {
      stripTicks[i].className = i < cut ? 'ok' : '';
    }
  }
  function setProgress(message, percent) {
    var pct = typeof percent === 'number' && isFinite(percent) ? percent : state.progress;
    state.progress = Math.max(state.progress, Math.min(100, pct));
    $('#work-pct').textContent = Math.round(state.progress) + '%';
    $('#bar-fill').style.width = state.progress + '%';
    if (message) $('#work-msg').textContent = message;
    paintStrip(state.progress);
    advanceSteps(message);
  }

  var STEPS = ['Reading the video', 'Planning the bitrate', 'Encoding pass 1 of 2', 'Encoding pass 2 of 2', 'Verifying the saved file'];
  var stepIndex = 0;
  function renderSteps() {
    stepsEl.innerHTML = STEPS.map(function (label, i) {
      var cls = i < stepIndex ? 'done' : (i === stepIndex ? 'on' : '');
      return '<li class="' + cls + '">' + label + '</li>';
    }).join('');
  }
  function advanceSteps(message) {
    if (!message) return;
    var next = stepIndex;
    if (/Reading video info/i.test(message)) next = 0;
    else if (/Planning|retry|Lowering/i.test(message)) next = 1;
    else if (/pass 1 of 2/i.test(message)) next = 2;
    else if (/pass 2 of 2/i.test(message)) next = 3;
    else if (/Checking|Done/i.test(message)) next = 4;
    if (next > stepIndex) { stepIndex = next; renderSteps(); }
  }

  function startWorking() {
    state.progress = 0;
    stepIndex = 0;
    renderSteps();
    paintStrip(0);
    $('#work-pct').textContent = '0%';
    $('#bar-fill').style.width = '0%';
    $('#work-msg').textContent = 'Starting…';
    cancelBtn.disabled = false;
    cancelBtn.textContent = 'Cancel';
    zone.dataset.state = 'working';
    setBusy(true);
    homeVideo.pause();
  }
  function stopWorking() {
    setBusy(false);
    zone.dataset.state = state.path ? 'ready' : 'idle';
    cancelBtn.disabled = false;
    cancelBtn.textContent = 'Cancel';
  }

  form.addEventListener('submit', function (e) {
    e.preventDefault();
    if (go.disabled || state.working || state.inspecting) return;
    if (!state.info) { error('Choose a video file first.'); return; }
    if (!api || !api.shrink) { error('Preview only. Run the desktop app to shrink videos.'); return; }
    error('');
    startWorking();
    var off = api.onProgress(function (message, percent) {
      if (state.working) setProgress(message, percent);
    });
    api.shrink({
      path: state.path,
      start: state.start,
      end: state.end
    }).then(function (r) {
      off();
      state.working = false;
      timeline.style.pointerEvents = '';
      editor.classList.remove('locked');
      startInput.disabled = false;
      endInput.disabled = false;
      pathInput.disabled = false;
      showResult(r);
    }).catch(function (err) {
      off();
      stopWorking();
      error(String(err && err.message ? err.message : err));
    });
  });

  cancelBtn.addEventListener('click', function () {
    if (!state.working) return;
    cancelBtn.disabled = true;
    cancelBtn.textContent = 'Cancelling…';
    if (api && api.cancel) api.cancel().catch(function () { /* the run rejection settles the UI */ });
  });

  // ---- result page --------------------------------------------------------

  function resultStrip(trimmedSeconds, totalSeconds) {
    var el = $('#res-strip');
    var levels = tickLevels(STRIP_N);
    var pct = totalSeconds > 0 ? Math.max(0, Math.min(1, trimmedSeconds / totalSeconds)) : 0;
    var cut = pct > 0 ? Math.max(1, Math.round(STRIP_N * pct)) : 0;
    if (pct >= 1) cut = STRIP_N - 1; // always show at least some kept material
    el.innerHTML = '';
    for (var i = 0; i < STRIP_N; i++) {
      var t = document.createElement('i');
      t.style.height = levels[i] + '%';
      t.className = i < cut ? 'bad' : 'ok';
      el.appendChild(t);
    }
  }

  function addFileCard(entry) {
    var tpl = $('#file-template').content.cloneNode(true);
    var input = tpl.querySelector('.path');
    tpl.querySelector('.file-label').textContent = entry.label;
    tpl.querySelector('.file-size').textContent = entry.size;
    tpl.querySelector('.fn').textContent = entry.name;
    input.value = entry.path;
    tpl.querySelector('.fd').textContent = entry.detail;
    input.addEventListener('click', function () { input.select(); });
    var openBtn = tpl.querySelector('.open');
    if (api && api.openPath) {
      var fail = function () {
        openBtn.textContent = 'Open failed';
        setTimeout(function () { openBtn.textContent = 'Open'; }, 1400);
      };
      openBtn.addEventListener('click', function () {
        api.openPath(entry.path).then(function (err) { if (err) fail(); }).catch(fail);
      });
    } else {
      openBtn.hidden = true;
    }
    tpl.querySelector('.copy').addEventListener('click', function (e) {
      var btn = e.currentTarget;
      input.select();
      if (api && api.copyText) {
        api.copyText(entry.path).catch(function () { /* text stays selected */ });
      } else if (navigator.clipboard) {
        navigator.clipboard.writeText(entry.path).catch(function () { /* text stays selected */ });
      }
      btn.textContent = 'Copied';
      setTimeout(function () { btn.textContent = 'Copy'; }, 1400);
    });
    tpl.querySelector('.folder').addEventListener('click', function (e) {
      var btn = e.currentTarget;
      if (!api || !api.showInFolder) return;
      api.showInFolder(entry.path).then(function () {
        btn.textContent = 'Shown';
        setTimeout(function () { btn.textContent = 'Folder'; }, 1400);
      }).catch(function () {
        btn.textContent = 'Failed';
        setTimeout(function () { btn.textContent = 'Folder'; }, 1400);
      });
    });
    $('#res-files').appendChild(tpl);
  }

  function showResult(r) {
    home.hidden = true;
    resultPage.hidden = false;
    clearHomePreview();
    clearResultPreview();

    var out = r.output || {};
    var trim = r.trim || {};
    var plan = r.plan || {};
    var input = r.input || {};
    var total = num(input.duration_seconds, 0);
    var trimmed = num(trim.trimmed_seconds, 0);
    var under = out.under_limit === true && num(out.size_bytes, 0) <= num(out.max_bytes, 20000000);

    var chip = $('#res-chip');
    chip.className = under ? 'chip' : 'chip warn';
    chip.textContent = under ? 'Under 20 MB' : 'Over the limit';
    $('#res-title').textContent = under ? 'Discord-ready video saved.' : 'Saved over the limit.';
    $('#res-name').textContent = (r.original_name ? r.original_name + '  →  ' : '') + (out.name || '');

    var warning = $('#res-warning');
    var noteText = '';
    if (!under) {
      noteText = 'The measured file is ' + mb(num(out.size_bytes, 0)) + ', above the 20 MB cap.';
    } else if (input.audio_codec && !out.audio_codec) {
      noteText = 'Audio was dropped to fit under 20 MB.';
    }
    if (noteText) {
      warning.hidden = false;
      warning.className = 'notice ' + (under ? 'warn' : '');
      warning.textContent = noteText;
    } else {
      warning.hidden = true;
    }

    resultStrip(trimmed, total);
    $('#res-trimmed').textContent = clock(trimmed);
    $('#res-kept').textContent = clock(num(out.duration_seconds, num(trim.duration_seconds, 0)));

    $('#res-size').textContent = mb(num(out.size_bytes, 0));
    $('#res-size-label').textContent =
      Number(num(out.size_bytes, 0)).toLocaleString() + ' bytes / ' +
      Number(num(out.max_bytes, 20000000)).toLocaleString() + ' max';
    var reduction = num(out.reduction_percent, 0);
    $('#res-reduction').textContent = reduction > 0 ? reduction.toFixed(1) + '%' : '—';
    $('#res-duration').textContent = clock(num(out.duration_seconds, 0));

    var evidence = [];
    evidence.push(
      'Measured ' + Number(num(out.size_bytes, 0)).toLocaleString() + ' bytes on disk — ' +
      Number(num(out.headroom_bytes, 0)).toLocaleString() + ' bytes under the ' +
      Number(num(out.max_bytes, 20000000)).toLocaleString() + ' byte cap.'
    );
    var audioLine = out.audio_codec
      ? 'AAC ' + (num(plan.audio_kbps, 0)) + ' kbps, ' + (out.audio_channels || input.audio_channels || 2) + ' channel(s)'
      : 'no audio';
    evidence.push(
      'H.264 ' + out.width + '×' + out.height + ' at ' + num(plan.video_kbps, 0) + ' kbps (' +
      (plan.scaled ? 'scaled from ' + input.width + '×' + input.height : 'source resolution') +
      ') + ' + audioLine + ', yuv420p.'
    );
    evidence.push(
      'Two-pass encode, ' + num(out.attempts, 1) + ' attempt(s). Output duration ' +
      num(out.duration_seconds, 0).toFixed(3) + ' s vs requested ' +
      num(trim.duration_seconds, 0).toFixed(3) + ' s (difference ' +
      Math.abs(num(out.duration_delta_seconds, 0)).toFixed(3) + ' s).'
    );
    evidence.push(
      'Faststart ' + (out.faststart ? 'verified (index before media data)' : 'not confirmed') +
      '; trimmed range re-encoded, not stream-copied. Original file left untouched.'
    );
    var list = $('#res-evidence');
    list.innerHTML = '';
    evidence.forEach(function (text) {
      var li = document.createElement('li');
      li.textContent = text;
      list.appendChild(li);
    });

    $('#res-files').innerHTML = '';
    var detail = 'MP4 · H.264 ' + out.width + '×' + out.height + ' · ' +
      num(plan.video_kbps, 0) + ' kbps video' +
      (out.audio_codec ? ' · AAC ' + num(plan.audio_kbps, 0) + ' kbps audio' : ' · no audio') +
      ' · ' + clock(num(out.duration_seconds, 0)) +
      ' · ' + (out.faststart ? 'faststart' : 'no faststart');
    addFileCard({
      label: 'Final video',
      size: mb(num(out.size_bytes, 0)),
      name: out.name || base(out.path || ''),
      path: out.path || '',
      detail: detail
    });
    $('#res-note').textContent = r.saved_note || '';
    $('#res-dir').textContent = r.output_dir || '';
    $('#res-caveat').textContent = r.original_path
      ? 'Original kept untouched: ' + r.original_path
      : 'Original kept untouched.';

    if (r.preview_url) {
      resVideo.src = r.preview_url;
      resVideo.load();
      resPreview.hidden = false;
    }
  }

  function reset() {
    resultPage.hidden = true;
    home.hidden = false;
    clearResultPreview();
    pathInput.value = '';
    showPathState('');
    window.scrollTo(0, 0);
  }
  $('#res-again').addEventListener('click', function (e) { e.preventDefault(); reset(); });

  // ---- boot ---------------------------------------------------------------

  var sample = $('#use-sample');
  if (sample) {
    sample.addEventListener('click', function () {
      if (state.working) return;
      var p = sample.dataset.path || '';
      if (!p) return;
      clearTimeout(pathTimer);
      selectPath(p);
      pathInput.focus();
    });
  }
  if (api && api.info) {
    api.info().then(function (info) {
      $('#version').textContent = 'v' + info.engineVersion;
      if (info.samplePath && sample) {
        sample.dataset.path = info.samplePath;
        sample.hidden = false;
      }
    }).catch(function () {
      // The version label is optional.
    });
  }

  showPathState('');
})();
