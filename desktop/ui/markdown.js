// Small, safe markdown renderer: everything is HTML-escaped first.
// Covers headings, lists, task lists, code blocks, tables, quotes, verdict lines.
(function () {
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  function inline(s) {
    return s.split(/(`[^`]*`)/).map((part, i) => i % 2
      ? `<code>${esc(part.slice(1, -1))}</code>`
      : esc(part)
          .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
          .replace(/(^|[^*\w])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>")
          .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>')
    ).join("");
  }

  function markdown(src) {
    const lines = String(src).replace(/\r\n?/g, "\n").split("\n");
    const out = []; let para = [], list = null;
    const flush = () => { if (para.length) out.push(`<p>${inline(para.join(" "))}</p>`); para = []; };
    const close = () => { if (list) out.push(`</${list}>`); list = null; };
    const open = (t) => { if (list !== t) { close(); out.push(`<${t}>`); list = t; } };
    for (let i = 0; i < lines.length; i++) {
      const l = lines[i]; let m;
      if (/^\s*```/.test(l)) {
        flush(); close(); const buf = [];
        while (++i < lines.length && !/^\s*```/.test(lines[i])) buf.push(lines[i]);
        out.push(`<pre><code>${esc(buf.join("\n"))}</code></pre>`);
      } else if ((m = l.match(/^\s*(?:VERDICT:\s*)?(PASS|CHANGES|APPROVE|ESCALATE)\s*$/))) {
        flush(); close(); out.push(`<div class="verdict ${m[1]}">${esc(l.trim())}</div>`);
      } else if ((m = l.match(/^(#{1,6})\s+(.*)$/))) {
        flush(); close(); const n = Math.min(m[1].length, 3); out.push(`<h${n}>${inline(m[2])}</h${n}>`);
      } else if ((m = l.match(/^\s*[-*]\s+\[([ xX])\]\s+(.*)$/))) {
        flush(); open("ul"); out.push(`<li class="task">${m[1] === " " ? "☐" : "☑"} ${inline(m[2])}</li>`);
      } else if ((m = l.match(/^\s*[-*+]\s+(.*)$/))) {
        flush(); open("ul"); out.push(`<li>${inline(m[1])}</li>`);
      } else if ((m = l.match(/^\s*\d+[.)]\s+(.*)$/))) {
        flush(); open("ol"); out.push(`<li>${inline(m[1])}</li>`);
      } else if ((m = l.match(/^\s*>\s?(.*)$/))) {
        flush(); close(); out.push(`<blockquote>${inline(m[1])}</blockquote>`);
      } else if (/^\s*(-{3,}|\*{3,})\s*$/.test(l)) {
        flush(); close(); out.push("<hr>");
      } else if (/^\s*\|.*\|\s*$/.test(l)) {
        flush(); close(); const rows = [];
        for (; i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i]); i++)
          if (!/^\s*\|[\s:|-]+\|\s*$/.test(lines[i])) rows.push(lines[i].trim().slice(1, -1).split("|").map((c) => inline(c.trim())));
        i--;
        out.push(`<table>${rows.map((r, k) => `<tr>${r.map((c) => k ? `<td>${c}</td>` : `<th>${c}</th>`).join("")}</tr>`).join("")}</table>`);
      } else if (!l.trim()) {
        flush(); close();
      } else {
        close(); para.push(l.trim());
      }
    }
    flush(); close();
    return out.join("\n");
  }

  window.esc = esc;
  window.markdown = markdown;
})();
