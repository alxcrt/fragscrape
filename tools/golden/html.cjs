'use strict';
// Golden data for src/html.rs: what cheerio (parse5 underneath) and htmlparser2 answer.
//
//   mise exec node@22 -- node tools/golden/html.cjs
//
// Writes tests/golden/html/trees.json (the tree each text becomes, and the tree written out
// again), queries.json (chains of cheerio calls and their answers) and tags.json (the start
// tags htmlparser2's streaming Parser reports). Reaches nothing but the oracle's
// node_modules; the same seed gives the same files.
//
// A wider net, not kept in the repository: HTML_GOLDEN_OUT=<folder> HTML_GOLDEN_SCALE=20
// (twenty times the random pages, no sampling of the chains, other seeds with
// HTML_GOLDEN_SEED=<n>), then `HTML_GOLDEN=<folder> cargo test --lib html::`.

const fs = require('node:fs');
const path = require('node:path');

const ORACLE = require('../e2e/lib/common.cjs').oraclePath();
const cheerio = require(`${ORACLE}/node_modules/cheerio`);
const { Parser } = require(`${ORACLE}/node_modules/htmlparser2`);

const OUT = process.env.HTML_GOLDEN_OUT || path.join(__dirname, '..', '..', 'tests', 'golden', 'html');
const SCALE = Number(process.env.HTML_GOLDEN_SCALE || 1);
const SEED = Number(process.env.HTML_GOLDEN_SEED || 0);

// ---------- a random source that is the same on every run ----------

function random(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  next.int = n => Math.floor(next() * n);
  next.pick = list => list[next.int(list.length)];
  next.chance = p => next() < p;
  return next;
}

// ---------- the documents ----------

// [name, html] read as whole pages; a name ending in "#" is read as a fragment too
const PAGES = [
  ['empty', ''],
  ['text only', 'just text'],
  ['spaces only', '  \n\t '],
  ['plain page', '<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>A &amp; B</title></head><body class="home page"><h1 id="t">Title</h1><p>One <b>two</b> three</p></body></html>'],
  ['no html or body #', '<div class="a"><span>x</span> y </div><p>z'],
  ['head parts in body', '<p>a</p><title>T</title><meta name="x" content="y"><link rel="stylesheet" href="s.css"><base href="/"><style>p{}</style><p>b</p>'],
  ['text before head', 'x<head><title>t</title></head><body>y</body>'],
  ['comment places', '<!-- before --><!DOCTYPE html><!-- after doctype --><html><!-- in html --><head><!-- in head --></head><!-- between --><body><!-- in body --></body><!-- after body --></html><!-- after html -->'],
  ['doctypes', '<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd"><html><body>x</body></html>'],
  ['doctype odd', '<!doctype HTML5 system "about:legacy-compat"><p>x'],
  ['doctype nameless', '<!DOCTYPE><p>x'],
  ['doctype later', '<p>x</p><!DOCTYPE html><p>y</p>'],
  ['bogus comments #', '<p>a<!x>b<?php echo 1; ?>c</3>d<!-->e<!--->f<!-- a -- b --!>g<!--x'],
  ['bom', '﻿<p>x</p>'],
  ['bom inside', '<p>﻿x﻿</p>'],
  ['newlines #', '<p>a\r\nb\rc\nd</p><pre>\nfirst\n</pre><textarea>\n\nt</textarea><listing>\nl</listing>'],
  ['nul #', '<p>a\u0000b</p><script>a\u0000b</script><svg>a\u0000b</svg><textarea>a\u0000</textarea>'],
  ['unclosed p and lists #', '<p>one<p>two<ul><li>a<li>b<ul><li>c</ul><li>d</ul><dl><dt>t<dd>d<dt>t2<dd>d2</dl><p>three<div>four<p>five</div>six'],
  ['headings #', '<h1>a<h2>b</h2>c</h1><h3>d<h3>e</h3></h3>'],
  ['misnested formatting #', '<b>1<i>2</b>3</i>4<p><b>5<p>6</b>7<a href="x">8<a href="y">9</a>0</a><nobr>a<nobr>b</nobr></nobr>'],
  ['adoption agency #', '<b><p>x</b>y</p><a><div><a>z</a></div></a><font><p>q</font>r</p><s><u><em><strong><big><small><tt><code>deep<div>block</s>after'],
  ['formatting across cells', '<table><tr><td><b>x<td>y</b><td><i>z</table>w'],
  ['table without tbody', '<table><tr><td>1</td><td>2</td></tr><tr><th>3</th></tr></table>'],
  ['table parts', '<table><caption>c</caption><colgroup><col span="2"><col></colgroup><thead><tr><th>h</th></tr></thead><tbody><tr><td>b</td></tr></tbody><tfoot><tr><td>f</td></tr></tfoot></table>'],
  ['foster parenting', '<table>text<b>bold</b><tr>more<td>cell</td>after</tr><div>div</div><input type="hidden"><input type="text"><form><script>s</script></table>'],
  ['table in table', '<table><tr><td><table><tr><td>in</td></tr></table></td></tr><table><tr><td>second</td></tr></table></table>'],
  ['stray table tags #', '<div></td></tr></table><td>x</td><tr><th>y</th></tr><caption>c</caption><col><tbody><thead></div>'],
  ['table cell fragments #', '<td>a</td><td>b</td><tr><td>c</td></tr><li>d<li>e<option>f<option>g'],
  ['entities #', '<p title="a &amp; b &lt; &quot;c&quot; &copy &copy; &notit; &notin; &amp= &ampx &#65; &#x41; &#x80; &#0; &#xD800; &#x110000; &#9999999999; &unknown; & &; &#; &#x; &#xz;">&amp; &lt;b&gt; &nbsp;|&copy|&copy;|&notit;|&notin;|&ampx|&#65;&#x41;&#x80;&#150;&#0;&#xD800;&#x110000;&#9999999999;|&unknown;|&|&;|&#;|&#x;|&AMP;|&AMP|&Aacute|&aacute|&NotEqualTilde;|&nvlt;|&bne;</p>'],
  ['entities in raw text #', '<title>a &amp; b &lt;x&gt;</title><textarea>&amp; &lt;</textarea><script>&amp; "x" <b></script><style>&amp; a>b{}</style><xmp>&amp;<b></xmp><noscript>&amp;<b>n</b></noscript><iframe>&amp;<b></iframe><noembed>&amp;<b></noembed><noframes>&amp;<b></noframes>'],
  ['script contents #', '<script>if (a < b && c > d) { document.write("</div>"); }</script><script type="application/ld+json">{"@type":"Product","name":"A &amp; B <\\/script>"}</script><script><!-- <script> x </script> --></script>y'],
  ['script unclosed', '<body><script>var a = 1;<p>not a tag'],
  ['style and title unclosed', '<title>t<p>x'],
  ['textarea unclosed #', '<textarea><p>x</p>'],
  ['plaintext #', '<p>a<plaintext><b>x</b></p>&amp;'],
  ['noscript in head', '<head><noscript><link rel="x"><p>y</p></noscript></head><body><noscript><img src="a.png"></noscript>z'],
  ['template #', '<template id="t"><p class="in">inside <b>t</b></p><template><i>nested</i></template>tail</template><p class="out">outside</p><div><template><tr><td>cell</td></tr></template></div>'],
  ['template in table', '<table><template><tr><td>x</td></tr></template><tr><td>y</td></tr></table>'],
  ['template in head', '<head><template><title>no</title><div>d</div></template></head><body>b'],
  ['svg #', '<svg width="10" viewbox="0 0 1 1" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><g class="a b"><path d="M0 0"/><circle r="1"></circle><a xlink:href="#x" href="#y" xml:lang="en" xlink:title="t">link</a><foreignobject><p class="in">html <b>in</b> svg</p></foreignobject><title>svg <b>title</b></title><desc><div>d</div></desc><text>t<tspan>s</tspan></text><![CDATA[<raw> & data]]><lineargradient gradientunits="x" attributename="y"/></g></svg><p>after</p>'],
  ['svg breakout #', '<svg><g><p>out</p><circle/></g></svg><svg><font>stays</font><font color="red">leaves</font></svg><svg><b>b</b><image href="i.png"/><script>a<b</script><style>a<b</style></svg>'],
  ['svg self closing #', '<svg><a/><b/>x<br/><div/>y</svg><div/>z<span/>w<p/>v'],
  ['math #', '<math display="block" definitionurl="u" xlink:href="h"><mi mathvariant="bold">x</mi><mo>=</mo><mtext><b>html</b> in mtext</mtext><annotation-xml encoding="text/html"><p>html</p></annotation-xml><annotation-xml encoding="application/xhtml+xml"><span>x</span></annotation-xml><annotation-xml encoding="other"><p>out</p></annotation-xml><ms>a<mglyph/><malignmark/></ms><semantics><annotation>t</annotation></semantics></math>'],
  ['math in svg in math #', '<math><mi><svg><foreignObject><math><mn>1</mn></math></foreignObject></svg></mi></math>'],
  ['select plain #', '<select name="s" id="s"><option value="1">One</option><option selected>Two</option><optgroup label="g"><option disabled>Three<option>Four</optgroup></select>'],
  ['forms #', '<form action="/f"><input type="radio" name="r"><input type="checkbox" checked><input type="text" value="v" disabled readonly required><input type="checkbox" value="c"><input value=""><input type="RADIO"><button type="submit" disabled="disabled">Go</button><textarea name="t">x</textarea><label for="i">l</label><form>nested</form></form><video controls autoplay loop></video><details open><summary>s</summary>d</details><script async defer src="x.js"></script><p hidden="until-found" multiple autofocus scoped>p</p>'],
  ['form pointer', '<table><form id="f"><tr><td><input name="a"></td></tr></form></table><form><div></form><input name="b"></div>'],
  ['attributes #', '<div A="1" a="2" b = "3" c=4 d=\'5\' e f="" g=">" h="a\nb" i=\'"\' j="\'" k=a/b l=a"b" m==x n="1"n2="2" data-x-y="z" aria-label="lbl" style="color: red" 0="zero" 10="ten" 2="two" 01="oh one" -1="neg" 1.5="dot" 4294967295="big" 4294967294="max">x</div><p class="a" class="b" CLASS="c">dup</p>'],
  ['attribute order #', '<i b="1" 3="x" a="2" 1="y" 2="z" c="3" 0="w">i</i><i z y x 9 8 7>j</i>'],
  ['class spaces #', '<p class="a b">1</p><p class="a\tb">2</p><p class="a\nb">3</p><p class="a\fb">4</p><p class="a\rb">5</p><p class="a b">6</p><p class="a b">7</p><p class="a﻿b">8</p><p class="a\u000bb">9</p><p class=" a ">10</p><p class="ab">11</p><p class="A">12</p><p class="a　b">13</p><p class="a​b">14</p><p class="a-b a_b">15</p><p class="">16</p><p class>17</p><p class="a b">18</p><p class="a b">19</p><p class="a\u0085b">20</p>'],
  ['case #', '<DIV ID="Main" Class="Big Box" DATA-Role="Page"><SPAN Title="Hello World">Mixed</SPAN><Input TYPE="TEXT" NAME="Q"><a HREF="/Perfumes/Dior/Sauvage" REL="NoFollow" hreflang="EN-us" lang="en-GB">link</a></DIV>'],
  ['non latin #', '<h1 class="p_name_h1" itemprop="name">Шанель №5 <span itemprop="brand"><span itemprop="name">Chanel</span></span></h1><p lang="ja">香水 — 東京</p><p dir="rtl" title="عطر">عود ملكي</p><p class="émoji ñ">🌸 é 👩‍👧 ǅ İstanbul ß ſ K</p><div id="日本" class="Ünïcode κλάση">名前</div>'],
  ['custom elements #', '<pyramid-level-new notes="top"><div class="pyramid-note-label">Bergamot</div><pyramid-note>Lemon</pyramid-note></pyramid-level-new><pyramid-level-new notes="base"><div class="pyramid-note-label">Musk</div></pyramid-level-new><x-a><x-b/>in</x-a>'],
  ['nested lists #', '<ul id="l"><li class="i first">1<ul><li class="i">1.1</li><li class="i">1.2<ol><li>1.2.1</li></ol></li></ul></li><li class="i">2</li><li class="i last">3</li></ul><ol><li>x</li></ol>'],
  ['siblings #', '<div id="s"><i>0</i>t<b class="x">1</b><!--c--><b>2</b> <i class="x">3</i><b class="x y">4</b><u>5</u><b>6</b></div><div id="e"></div><div id="w"> </div><div id="c"><!--only comment--></div><div id="o"><p>only</p></div>'],
  ['links #', '<a href="/Perfumes/Dior/Sauvage">a</a><a href="/perfume/x-1.html" title="X One">b</a><a href="https://example.test/Release_Years/2015">c</a><a href="/noses/Jean_Claude.html">d</a><a href="/Brands">e</a><a href="/x/Brands">f</a><a href="">g</a><a>h</a><a href="/accords-search/?q=1">i</a><a href="/PERFUMES/X">j</a><a name="n" href="#">k</a>'],
  ['frameset', '<html><head><title>f</title></head><frameset cols="50%,50%"><frame src="a.html"><frame src="b.html"><noframes><p>no frames</p></noframes></frameset></html>'],
  ['after body', '<body><p>a</p></body><p>b</p></html><p>c</p> <!--d-->'],
  ['body twice', '<html a="1"><body b="2"><p>x</p><html a="9" c="3"><body b="9" d="4"><p>y</p>'],
  ['void and odd tags #', '<br><br/></br><hr><img src="a" alt="A &quot;q&quot;"><image src="b"><input><wbr><embed src="e"><area><param name="p"><source><track><keygen><meta><link><basefont><bgsound><col></p><menu><li>m</menu><dir><li>d</dir><center>c</center><marquee>m<p>p</marquee><object><p>o</object><applet><p>a</applet>'],
  ['ruby #', '<ruby>漢<rp>(</rp><rt>kan</rt><rp>)</rp>字<rt>ji<rb>b<rtc>c</ruby>'],
  ['buttons and nesting #', '<button>a<button>b</button></button><a>1<table><tr><td><a>2</a></td></tr></table></a><p><table><tr><td>t</td></tr></table></p><li><div><li>x</li></div></li><dd><p><dd>y'],
  ['pre and whitespace #', '<pre>  keep\n  this </pre><p>  a   b\n\tc  </p> <span> </span>\n<div>\n</div>'],
  ['iframe and embeds #', '<iframe src="x"><p>raw</p></iframe><object data="o"><param name="a" value="b">fallback</object><noembed><p>raw</p></noembed>'],
  ['dialog details search #', '<p>a<details>b<summary>c</summary></details><p>d<dialog>e</dialog><p>f<address>g</address><p>h<figure>i<figcaption>j</figcaption></figure><p>k<hgroup>l</hgroup><p>m<main>n</main><p>o<nav>p</nav><p>q<fieldset>r</fieldset><p>s<xmp>t</xmp><p>u<menu>v</menu>'],
  ['end tags #', '</div></span>a</p>b</br>c</body>d</html>e</x></>f</ >g</a b="c">h<div></DIV   >i'],
  ['broken tags #', '<div class="a"<span>x</span><p <b>y</b></p>< p>z<a href="x>q</a>"r</a><1>s<->t<a/b=c>u</a><i/>v<div / id=x>w<b a="1"/c="2">x'],
  ['unfinished tag', '<p>x<div class="a'],
  ['unfinished tag 2', '<p>x<div class="a" '],
  ['unfinished comment', '<p>x<!-- never closed <b>y</b>'],
  ['unfinished cdata #', '<svg><![CDATA[x]]y<b>'],
  ['cdata in html #', '<p><![CDATA[x]]></p>'],
  ['deep', `${'<div><span>'.repeat(300)}x${'</span></div>'.repeat(300)}`],
  ['deep 30', `${'<div><span>'.repeat(30)}x${'</span></div>'.repeat(30)}`],
  ['deep formatting', `${'<b>'.repeat(40)}x${'<p>'}y`],
  ['many siblings', `<ul>${Array.from({ length: 120 }, (_, i) => `<li class="n${i % 7} ${i % 2 ? 'odd' : 'even'}" data-i="${i}">item ${i}</li>`).join('')}</ul>`],
  [
    'perfume card #',
    '<div class="pgrid"><div class="col"><div class="image"><a href="/Perfumes/Dior/Sauvage"><img src="https://media.parfumo.com/perfumes/aa/bb/x_120.jpg" alt="Sauvage" class="prog_img"></a></div><div class="name"><a href="https://www.parfumo.com/Perfumes/Dior/Sauvage">Sauvage <span class="label_a">Eau de Parfum</span></a> <i class="fa fa-mars blue"></i></div><div class="brand"><a href="/Perfumes/Dior">Dior</a> <span class="release_year">2018</span></div><div class="av_scent">8.1 <span class="tv">1234</span></div></div><div class="col"><div class="name"><a href="/Perfumes/Chanel/No_5">N°5</a></div></div></div><div class="pgrid-small"><div class="col"><div class="name"><a href="/Perfumes/A/B">B</a></div></div></div>',
  ],
  [
    'perfume page #',
    '<h1 class="p_name_h1" itemprop="name">Aventus <span itemprop="brand" itemscope itemtype="https://schema.org/Brand"><span><a href="/Perfumes/Creed"><span itemprop="name">Creed</span></a> <a href="/Release_Years/2010"><span class="label_a">2010</span></a></span></span></h1><div class="p_gender_big lightgrey"><i class="fa fa-mars"></i></div><div itemprop="aggregateRating" itemscope itemtype="https://schema.org/AggregateRating"><span itemprop="ratingValue">8.4</span> / 10 <span itemprop="ratingCount">12345</span> Ratings</div><div class="notes_list"><div class="pyramid_block nb_t"><span class="clickable_note_img" data-nt="t"><span class="nowrap pointer"><img alt="Bergamot" src="b.jpg">Bergamot</span></span></div></div><div class="s-circle-container"><div class="text-xs grey">Fruity</div></div><div class="barfiller_element" data-type="scent"><span class="text-lg bold">8.4</span><span class="lightgrey text-2xs upper">12345 Ratings</span></div><div itemprop="description"><span>A</span> bold <script>x()</script>scent<style>.a{}</style>.</div>',
  ],
  [
    'microdata #',
    '<div itemscope itemtype="https://schema.org/Product"><span itemprop="name">P</span><div itemprop="offers" itemscope itemtype="https://schema.org/Offer"><meta itemprop="price" content="12.50"><link itemprop="availability" href="https://schema.org/InStock"><span itemprop="priceCurrency">EUR</span></div><div itemprop="brand" itemscope><span itemprop="name">B</span></div></div><script type="application/ld+json">{"a":1}</script><script type="APPLICATION/LD+JSON">{"b":2}</script><script type="text/javascript">c</script>',
  ],
];

// Texts read only as fragments (`cheerio.load(html, null, false)`)
const FRAGMENTS = [
  ['fragment: text', 'a &amp; b'],
  ['fragment: rows', '<tr><td>1</td></tr>x<td>2</td>'],
  ['fragment: html parts', '<html><head><title>t</title></head><body class="b"><p>x</p></body></html>'],
  ['fragment: doctype', '<!DOCTYPE html><p>x</p>'],
  ['fragment: frameset', '<frameset><frame></frameset>x'],
  ['fragment: body attrs', '<body a="1"><p>x</p></body><body b="2">'],
  ['fragment: template', '<template><p>t</p></template><p>after</p>'],
  ['fragment: select', '<option>a</option><optgroup label="g"><option>b</option></optgroup>'],
  ['fragment: caption', '<caption>c</caption><colgroup><col></colgroup><thead><tr><td>x</td></tr></thead>'],
  ['fragment: script', '<script>a<b</script><style>c>d</style><noscript><p>n</p></noscript>'],
  ['fragment: comment', '<!--c--> text <!--d-->'],
  ['fragment: end tags', '</template></p>x</table></body></html>y'],
];

// ---------- random pages ----------

const TAGS = [
  'div', 'div', 'div', 'span', 'span', 'span', 'p', 'p', 'a', 'a', 'b', 'i', 'em', 'strong', 'u', 'ul', 'ol', 'li', 'li', 'dl', 'dt', 'dd', 'h1', 'h2', 'h3', 'table', 'thead', 'tbody', 'tfoot', 'tr',
  'tr', 'td', 'td', 'th', 'caption', 'colgroup', 'col', 'form', 'input', 'button', 'textarea', 'label', 'section', 'article', 'nav', 'header', 'footer', 'main', 'aside', 'img', 'br', 'hr',
  'script', 'style', 'noscript', 'title', 'template', 'svg', 'math', 'g', 'path', 'circle', 'foreignObject', 'desc', 'mi', 'mo', 'mtext', 'annotation-xml', 'pre', 'nobr', 'font', 'center', 'body',
  'html', 'head', 'meta', 'link', 'iframe', 'object', 'applet', 'marquee', 'xmp', 'noembed', 'noframes', 'rp', 'rt', 'ruby', 'x-el', 'pyramid-level-new', 'image', 'small', 'big', 'code', 'tt',
  's', 'address', 'blockquote', 'figure', 'fieldset', 'details', 'summary', 'menu', 'listing', 'wbr', 'area', 'embed', 'param', 'source', 'track', 'frame', 'frameset', 'base',
];
// Left out of the random pages on purpose: select, option, optgroup, hr inside select (see
// SELECTS below), plaintext (one is enough), and elements newer than the oracle's parser
const CLASSES = ['a', 'b', 'c', 'name', 'brand', 'col', 'pgrid', 'label_a', 'text-xs', 'fa', 'fa-mars', 'x', 'similar-perfume', 'notes_list', 'Big'];
const ATTRS = ['id', 'class', 'class', 'class', 'href', 'title', 'data-x', 'data-percentage', 'itemprop', 'itemscope', 'itemtype', 'type', 'name', 'value', 'src', 'alt', 'lang', 'rel', 'hidden', 'checked', 'notes', 'xlink:href', 'xml:lang', 'xmlns', 'encoding', 'color', 'A', 'style', '1', '0'];
const VALUES = ['', 'x', 'a b', ' a  b ', 'A', '/Perfumes/Dior/Sauvage', '/perfume/x-1.html', 'top', 'name', 'text/html', 'https://schema.org/Product', 'a&amp;b', 'a&b', '&lt;', 'q"q', "q'q", 'é', '香', '12.5', 'en', 'en-US', 'hidden', 'radio', 'checkbox', 'TEXT', 'a\tb', 'a\nb', 'x y z'];
const TEXTS = ['x', 'text', ' ', '  ', '\n', ' a b ', 'Top Notes', '8.4', '12345 Ratings', 'é', '香水', '🌸', '&amp;', '&lt;b&gt;', '&nbsp;', '&copy', '&#65;', '&bogus;', 'a < b', 'a > b', '"q"', "it's", 'by Dior', '\t', '\r\n'];
const ODD = ['</p>', '</div>', '</span>', '</b>', '</table>', '</td>', '</tr>', '</body>', '</html>', '</br>', '<!-- c -->', '<!--x-->', '<!x>', '<?pi?>', '<![CDATA[cd]]>', '</a>', '</template>', '</svg>', '</math>', '</li>', '</ul>', '</form>', '</h1>', '</script>', '</title>', '<', '>', '&', '</', '<>'];

function randomAttrs(rnd) {
  let out = '';
  const count = rnd.chance(0.5) ? 0 : 1 + rnd.int(3);
  for (let i = 0; i < count; i++) {
    const name = rnd.pick(ATTRS);
    const value = name === 'class' ? Array.from({ length: 1 + rnd.int(3) }, () => rnd.pick(CLASSES)).join(rnd.pick([' ', ' ', '  ', '\t', '\n'])) : rnd.pick(VALUES);
    const form = rnd.int(10);
    if (form === 0) out += ` ${name}`;
    else if (form === 1 && /^[\w./-]+$/.test(value)) out += ` ${name}=${value}`;
    else if (form === 2 && !value.includes("'")) out += ` ${name}='${value}'`;
    else out += ` ${name}="${value.replace(/"/g, '&quot;')}"`;
  }
  return out;
}

function randomHtml(rnd, depth, budget) {
  let out = '';
  const parts = 1 + rnd.int(depth === 0 ? 6 : 4);
  for (let i = 0; i < parts && budget.left > 0; i++) {
    budget.left--;
    const kind = rnd();
    if (kind < 0.3) out += rnd.pick(TEXTS);
    else if (kind < 0.36) out += rnd.pick(ODD);
    else {
      const tag = rnd.pick(TAGS);
      out += `<${tag}${randomAttrs(rnd)}${rnd.chance(0.04) ? '/' : ''}>`;
      if (depth < 6 && rnd.chance(0.75)) out += randomHtml(rnd, depth + 1, budget);
      // Mostly closed, sometimes not, sometimes by the wrong tag
      const close = rnd();
      if (close < 0.8) out += `</${tag}>`;
      else if (close < 0.87) out += `</${rnd.pick(TAGS)}>`;
    }
  }
  return out;
}

function randomPages(seed, count) {
  const rnd = random(seed);
  const out = [];
  for (let i = 0; i < count; i++) {
    let html = randomHtml(rnd, 0, { left: 10 + rnd.int(50) });
    const wrap = rnd.int(4);
    if (wrap === 0) html = `<!DOCTYPE html><html><head><title>t</title></head><body>${html}</body></html>`;
    else if (wrap === 1) html = `<body>${html}`;
    out.push([`random ${seed}.${i}`, html]);
  }
  return out;
}

// <select> is its own list: the oracle's parser reads odd contents of a select by the
// rules of its day (most tags inside are dropped); only what both read alike stands here
const SELECTS = [
  ['select: in a form', '<form><label>Sort <select name="o" class="sel"><option value="">Any</option><option value="n" selected="selected">Name</option></select></label></form>'],
  ['select: unclosed options', '<select><option>a<option>b<optgroup label="x"><option>c<optgroup label="y"><option>d</select>after'],
  ['select: text and comments', '<select> a <!--c--><option> b </option> c </select>'],
  ['select: in a table', '<table><tr><td><select><option>1</option></select></td></tr></table>'],
  ['select: option outside', '<div><option>a</option><optgroup><option>b</option></optgroup></div><p><option>c<p>d'],
  ['select: multiple', '<select multiple size="3"><option selected>a</option><option selected value="b">B</option></select>'],
];

// ---------- selectors ----------

const SELECTORS = [
  // Every selector the TypeScript passes to cheerio
  '*', '.av_scent', '.brand a[href*="/Perfumes/"]', '.clickable_note_img', '.fill[data-percentage]', '.image img', '.label_a', '.name > a[href*="/Perfumes/"]', '.name i.fa', '.notes_list',
  '.p_details_desc', '.p_gender_big i.fa', '.pgrid .col, .pgrid-small .col', '.price .label_a', '.price-cur', '.price-int', '.price-sup', '.prices-grid a.card', '.release_year',
  '.s-circle-container .text-xs', '.s-circle-container', '.sim_item', '.similar-perfume, .similar-fragrance, [class*="similar"] a', '.text-xs span', '.text-xs', '.tv', '[data-percentage]',
  '[data-type="scent"]', '[data-type="longevity"]', '[itemprop="description"]', '[itemprop="name"]', '[itemprop="ratingCount"]', '[itemprop="ratingValue"]', '[itemprop]', '[itemscope]',
  '[itemtype="https://schema.org/AggregateRating"]', '[itemtype="https://schema.org/Product"]', 'a[href$="/Brands"]', 'a[href*="/Perfumers/"]', 'a[href*="/Release_Years/"]',
  'a[href*="/accords-search/?"]', 'a[href^="/noses/"][href$=".html"]', 'body', 'h1', 'h1.p_name_h1', 'h2', 'img', 'img.p-main-img', 'img.prog_img', 'script[type="application/ld+json"]',
  'span, script, style', 'span', 'span.lightgrey.text-2xs', 'span.text-lg.bold', 'title', '.concentration, .perfume-concentration, .type', '.description, .perfume-description, .main-description, p.desc',
  '.gender, .perfume-gender', 'p, .description, .perfume-description, .main-description, p.desc', '.perfumer, [itemprop="creator"]', 'pyramid-level-new[notes="top"] .pyramid-note-label',
  // Tags, classes, ids
  'div', 'DIV', 'p', 'a', 'b', 'i', 'li', 'td', 'tr', 'tbody', 'table', 'html', 'head', 'svg', 'g', 'path', 'foreignObject', 'foreignobject', 'math', 'mi', 'annotation-xml', 'template', 'x-el', 'option',
  'input', 'script', 'style', 'noscript', 'textarea', 'ul', 'ol', 'form', 'section', 'font', 'em', 'strong', 'u', 'img, image', 'br', '.a', '.b', '.c', '.x', '.y', '.A', '.Big', '.a.b', '.b.a', '.a.a',
  '.name', '.col', '.fa', '.fa-mars', '.i', '.first', '.last', '.in', '.out', '.odd', '.n3', '.a-b', '.a_b', '.émoji', '.ñ', '.κλάση', '.Ünïcode', '#t', '#s', '#l', '#Main', '#main', '#日本', '#e', '#o',
  'div#s', 'p.a', 'li.i', 'b.x', 'b.x.y', 'i.x', 'span.label_a', 'a.card', 'div.col', '*.a', '*#s', 'div.a span', 'ul li', 'ul > li', 'ul ul li', 'ul > li > ul > li', 'li li', 'li > ol', 'body > div',
  'body > *', 'html > body', 'html > head > title', 'head > *', 'div > span', 'div > p', 'div div', 'div div div', 'p span', 'p > span', 'span > span', 'a > span', 'table td', 'table > tr', 'tr > td',
  'tbody > tr > td', 'div span a', 'div > * > a', '* > *', '* > * > * > * > *', '* *', 'li *', '#s > *', '#s *', '#l > li', '#l li', 'svg *', 'svg > g > *', 'math > *', 'template *', 'template > p', 'select > option',
  'select option', 'optgroup > option', 'form input', 'form > input', 'div p, div span', 'h1, h2, h3', 'li, li li', 'b, i, u', 'p,span', ' p , span ', 'div  >  p', 'div>p', 'ul>li>ul', 'a,b,i',
  // Siblings
  'b + b', 'b + i', 'i + b', 'b ~ b', 'b ~ i', 'i ~ b', 'i ~ u', 'b + *', '* + b', '* ~ *', 'li + li', 'li ~ li', 'li + li + li', 'p + p', 'p ~ p', 'div + div', 'div ~ div', 'h1 + div', 'h1 ~ div', 'td + td',
  'tr + tr', 'b.x + b', 'b.x ~ b.x', '#s > i + b', '#s > b ~ u', 'i ~ b + b', 'b + b ~ b', 'div > b + i', 'div b + i', 'li > ul + *', 'span + span', 'a + a', 'a ~ a', 'p + div p', 'i+b', 'i~b',
  // Attributes
  '[class]', '[id]', '[href]', '[title]', '[data-x]', '[data-i]', '[hidden]', '[checked]', '[disabled]', '[selected]', '[value]', '[type]', '[a]', '[A]', '[b]', '[e]', '[f]', '[0]', '[10]',
  '[class=a]', '[class="a"]', "[class='a']", '[class="a b"]', '[class="a  b"]', '[class~=a]', '[class~="a"]', '[class~="a b"]', '[class~=""]', '[class|=a]', '[class|="a"]', '[class^=a]',
  '[class^="a "]', '[class$=b]', '[class$="b"]', '[class*=a]', '[class*=" "]', '[class*=""]', '[class^=""]', '[class$=""]', '[class=""]', '[class!=a]', '[class!="a b"]', '[class!=""]', '[title!=x]',
  '[id=s]', '[id="S"]', '[id=Main]', '[id=main]', '[id="main" i]', '[id="MAIN" i]', '[id="main" s]', '[href^="/"]', '[href^="/Perfumes"]', '[href^="/perfumes"]', '[href^="/perfumes" i]',
  '[href$=".html"]', '[href$=".HTML"]', '[href$=".HTML" i]', '[href*="perfume"]', '[href*="Perfume"]', '[href*="PERFUME" i]', '[href*="/"]', '[href=""]', '[href="#"]', '[href]:not([href^="/"])',
  '[type=text]', '[type=TEXT]', '[type="text"]', '[type="Text"]', '[type="text" s]', '[type=radio]', '[type="RADIO"]', '[type^=te]', '[type^=TE]', '[type$=XT]', '[type*=EX]', '[type~=TEXT]',
  '[type|=TEXT]', '[type!=TEXT]', '[type!=radio]', '[type=checkbox]', '[rel=nofollow]', '[rel=NoFollow]', '[rel~=NOFOLLOW]', '[lang=en-gb]', '[lang|=en]', '[lang|=EN]', '[hreflang|=en]',
  '[hreflang|=EN]', '[hreflang=en-us]', '[data-role=Page]', '[data-role=page]', '[data-role=page i]', '[data-role="Page" s]', '[DATA-ROLE]', '[Data-Role=Page]', '[title="Hello World"]',
  '[title="hello world"]', '[title~=Hello]', '[title~=hello]', '[title^=Hello]', '[title$=World]', '[title*="o W"]', '[title*="O w" i]', '[name=q]', '[name=Q]', '[name="Q"]', '[checked=""]',
  '[checked=checked]', '[selected=selected]', '[disabled=disabled]', '[disabled=""]', '[hidden=until-found]', '[media=x]', '[method=get]', '[dir=rtl]', '[dir=RTL]', '[title="عطر"]',
  '[lang=ja]', '[lang=JA]', '[class~="émoji"]', '[class~="κλάση"]', '[class*="ÜNÏ" i]', '[class*="ünï" i]', '[class*="ΚΛΆΣΗ" i]', '[data-i="7"]', '[data-i=7]', '[data-i^="1"]', '[data-i$="0"]',
  '[data-i*="1"]', '[data-i|="1"]', '[data-i~="1"]', '[data-i!="1"]', 'li[data-i][class~=odd]', 'li[class~=odd][class~=n3]', '[notes]', '[notes=top]', '[notes="top"]', '[notes!=top]',
  '[itemprop=name]', '[itemprop~=name]', '[itemprop=brand] [itemprop=name]', '[itemscope] > [itemprop]', '[itemscope] [itemscope] [itemprop]', '[itemtype$="Product"]', '[itemtype*="schema.org"]',
  '[xlink\\:href]', '[href="#x"]', '[href="#y"]', '[xml\\:lang]', '[lang]', '[viewbox]', '[viewBox]', '[definitionurl]', '[definitionURL]', '[encoding="text/html"]', '[encoding="TEXT/HTML"]',
  '[style]', '[style*=red]', '[style*="color: red"]', '[aria-label]', '[aria-label=lbl]', '[data-x-y=z]', '[ class ]', '[ class = a ]', '[class = "a" ]', '[class~= a]', 'a[href][title]', 'a[title][href]',
  'a:not([href])', 'a[href]:not([title])', '[g=">"]', '[i="\\""]', "[j=\"'\"]", '[h="a\\a b"]', '[k="a/b"]', '[c="4"]', '[c=4]', '[d="5"]', '[0=zero]', '[10=ten]', '[m]', '[n]', '[n2]',
  // Structural pseudo-classes
  ':first-child', ':last-child', ':only-child', ':first-of-type', ':last-of-type', ':only-of-type', ':empty', ':root', 'li:first-child', 'li:last-child', 'li:only-child', 'li:first-of-type',
  'li:last-of-type', 'p:first-child', 'p:last-child', 'p:only-child', 'p:first-of-type', 'p:last-of-type', 'p:only-of-type', 'b:first-child', 'b:first-of-type', 'b:last-of-type', 'i:only-of-type',
  'u:only-of-type', 'div:empty', 'p:empty', 'span:empty', 'td:empty', 'i:empty', 'html:root', 'body:root', ':root > body', 'li:nth-child(1)', 'li:nth-child(2)', 'li:nth-child(3)', 'li:nth-child(0)',
  'li:nth-child(-1)', 'li:nth-child(odd)', 'li:nth-child(even)', 'li:nth-child(ODD)', 'li:nth-child(2n)', 'li:nth-child(2n+1)', 'li:nth-child(2n + 1)', 'li:nth-child( 2n - 1 )', 'li:nth-child(3n+2)',
  'li:nth-child(-n+3)', 'li:nth-child(-n + 3)', 'li:nth-child(n+3)', 'li:nth-child(n)', 'li:nth-child(-n)', 'li:nth-child(0n+2)', 'li:nth-child(+2)', 'li:nth-child(+n)', 'li:nth-child(+3n-1)',
  'li:nth-child(-2n+7)', 'li:nth-child(10n+1)', 'li:nth-child(n+1)', 'li:nth-child(1n+0)', 'li:nth-child(5n)', 'li:nth-child(-3n+10)', 'li:nth-child(7)', 'li:nth-child(100)', 'li:nth-child(3N+1)',
  'li:nth-last-child(1)', 'li:nth-last-child(2)', 'li:nth-last-child(odd)', 'li:nth-last-child(-n+2)', 'li:nth-last-child(n+2)', 'li:nth-last-child(3n)', 'b:nth-of-type(1)', 'b:nth-of-type(2)',
  'b:nth-of-type(odd)', 'b:nth-of-type(even)', 'b:nth-of-type(n+2)', 'b:nth-of-type(-n+2)', 'b:nth-last-of-type(1)', 'b:nth-last-of-type(2)', 'b:nth-last-of-type(even)', 'i:nth-of-type(2)',
  ':nth-child(1)', ':nth-child(2)', ':nth-child(even)', ':nth-child(n)', ':nth-last-child(1)', ':nth-of-type(2)', ':nth-last-of-type(2)', 'p:nth-child(2)', 'td:nth-child(2)', 'tr:nth-child(even) td',
  '#s > :nth-child(3)', '#s > :first-child', '#s > :last-child', '#s > b:first-of-type', '#s > .x:last-of-type', 'ul > :first-child', 'ul > :last-child > ul > :first-child',
  // :not, :is, :where, :matches, :has, :contains
  ':not(div)', ':not(*)', 'li:not(.i)', 'li:not(.first)', 'li:not(.first):not(.last)', 'li:not(.first, .last)', 'li:not(:first-child)', 'li:not(:nth-child(2n))', 'b:not(.x)', 'b:not(.x.y)',
  ':not(li) > ul', 'div:not(#s)', 'div:not([id])', 'p:not([class])', 'p:not(.a):not(.b)', ':not(:not(b))', 'b:not(i + b)', 'b:not(#s b)', ':is(b, i)', ':is(b, i).x', 'div :is(b, i)', ':is(ul, ol) > li',
  ':is(#s, #l) > :is(b, li)', ':where(b, i)', ':where(ul) li', ':matches(b, i)', 'div:has(b)', 'div:has(> b)', 'div:has(b.x)', 'div:has(> p)', 'div:has(p)', 'li:has(ul)', 'li:has(> ul)', 'li:has(li)',
  'li:has(ol)', 'ul:has(> li > ul)', 'ul:has(ol)', ':has(> b + i)', 'div:has(+ div)', 'b:has(+ b)', 'b:has(~ u)', 'i:has(~ b)', 'li:has(+ li)', 'div:has(b, p)', 'div:not(:has(b))', 'div:has(:not(b))',
  'li:has(li:has(li))', ':has(b):has(i)', 'html:has(body)', 'body:has(div)', '*:has(> :empty)', 'div:has(span.label_a)', 'a:has(span)', 'a:has(> span.label_a)', 'p:contains(x)', 'p:contains("x")',
  "p:contains('x')", ':contains(item 1)', 'li:contains(item 11)', 'li:contains(1.2)', 'li:contains("1.2.1")', 'div:contains(four)', 'b:contains(1)', 'b:contains()', ':contains(Dior)',
  'a:contains(Sauvage)', 'span:contains(Eau de)', 'p:contains(香水)', ':contains(é)', 'p:icontains(X)', 'li:icontains(ITEM 5)', ':icontains(dior)', 'h1:contains(Aventus)', 'div:contains(Ratings)',
  // Escapes and odd spellings
  '.a\\-b', '.a\\_b', '.\\61', '.\\61 ', '.\\000061', '#\\74', '#\\000074', '.text\\-xs', '.fa\\-mars', '#\\65E5\\672C', '.n\\33', '.n\\33 ', '.1a', '[class~=n\\33]', 'x\\-el', 'annotation\\-xml',
  '.\\C9moji', '#日本.Ünïcode', 'LI', 'Li.I', 'UL > LI', 'P.A', 'B.X', 'SVG', 'ForeignObject', 'MATH MI',
];

// Malformed selectors. Those cheerio refuses, the Rust has to refuse too
const REFUSED = [' ', ',', 'a,', ',a', 'a,,b', '>', 'a >', 'a > > b', '[', '[a', '[a=', '[a="b]', '[a=b', 'a[', '.', '#', 'a..b', 'a.#b', ':', '::', 'a:', ':not(', ':not(a', ':nth-child(', '(', ')', 'a)', '[]', '[=a]', '[a~]', '[a b]', ':unknown', ':unknown(a)', 'a:nth-child(x)', 'a:nth-child()', 'a:nth-child(2n+)', 'a:nth-child(n n)', '!a', 'a!', '$a', 'a b >', '@a', 'a{', '%', 'a + ', '~', '..a', '#', 'a#', '[a="b" x]', ':has()', ':not()', ':is()', 'a::before', 'a:hover:', '&', 'a&b', 'a|', '*|', 'a|b|c', 'ns|div', '[*|a]', '[ns|a]', '*|div', '|div', '.a b)', ':contains(', ':nth-of-type(a)', 'p:first-line', '::selection', 'a::after'];

// ---------- running a chain of calls ----------

/** Every node of a loaded page numbered as the tree is walked: parents before children. */
function numbered(root) {
  const ids = new Map();
  const stack = [root];
  while (stack.length) {
    const node = stack.pop();
    ids.set(node, ids.size);
    const children = node.children || [];
    for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]);
  }
  return ids;
}

const isElement = node => node.type === 'tag' || node.type === 'script' || node.type === 'style';

function load(html, fragment) {
  return fragment ? cheerio.load(html, null, false) : cheerio.load(html);
}

/**
 * A chain is its calls joined by " => ", each a name and at most one argument: `$ div.a`,
 * `find span`, `first`, `text`. The last call gives the answer.
 */
function run(html, fragment, chain) {
  // A fresh page each time: `.html()` of a template rearranges the tree it is called on
  const $ = load(html, fragment);
  const ids = numbered($.root()[0]);
  let at = null;
  try {
    for (const call of chain.split(' => ')) {
      const space = call.indexOf(' ');
      const name = space < 0 ? call : call.slice(0, space);
      const arg = space < 0 ? '' : call.slice(space + 1);
      switch (name) {
        case '$': at = $(arg); break;
        case 'root': at = $.root(); break;
        case 'find': at = at.find(arg); break;
        case 'children': at = at.children(); break;
        case 'contents': at = at.contents(); break;
        case 'parent': at = at.parent(); break;
        case 'parents': at = at.parents(); break;
        case 'closest': at = at.closest(arg); break;
        case 'next': at = at.next(); break;
        case 'prev': at = at.prev(); break;
        case 'nextAll': at = at.nextAll(); break;
        case 'prevAll': at = at.prevAll(); break;
        case 'siblings': at = at.siblings(); break;
        case 'first': at = at.first(); break;
        case 'last': at = at.last(); break;
        case 'eq': at = at.eq(Number(arg)); break;
        case 'slice': { const [from, to] = arg.split(' ').map(Number); at = at.slice(from, to); break; }
        case 'filter': at = at.filter(arg); break;
        case 'not': at = at.not(arg); break;
        case 'has': at = at.has(arg); break;
        case 'texts': at = at.filter((_, el) => el.type === 'text'); break;
        case 'ids': return at.toArray().map(node => ids.get(node)).join(' ');
        case 'len': return at.length;
        case 'text': return at.text();
        case 'html': return at.html();
        case 'outer': return $.html(at);
        case 'attr': { const value = at.attr(arg); return value === undefined ? null : value; }
        case 'hasClass': return at.hasClass(arg);
        case 'is': return at.is(arg);
        case 'names': return at.toArray().map(node => (isElement(node) ? node.name : '')).join(' ');
        case 'data': return at.toArray().map(node => (node.type === 'text' || node.type === 'comment' ? node.data : null));
        case 'each': return at.toArray().map(node => JSON.stringify([$(node).text(), $(node).attr('class') ?? null, $(node).html()]));
        case 'without': { const copy = at.clone(); copy.find(arg).remove(); return copy.text(); }
        default: throw new Error(`no call named ${name}`);
      }
    }
  } catch (error) {
    if (/no call named/.test(error.message)) throw error;
    return { refused: true };
  }
  throw new Error(`the chain "${chain}" ends without an answer`);
}

// ---------- trees ----------

const NAMESPACES = { 'http://www.w3.org/1999/xhtml': 'html', 'http://www.w3.org/2000/svg': 'svg', 'http://www.w3.org/1998/Math/MathML': 'math' };

/** The tree as lines: depth, what the node is, and its name, attributes or words. */
function tree($) {
  const lines = [];
  const stack = [[$.root()[0], 0]];
  while (stack.length) {
    const [node, depth] = stack.pop();
    let line;
    if (node.type === 'root') line = depth === 0 ? 'document' : 'fragment';
    else if (node.type === 'text') line = `text ${JSON.stringify(node.data)}`;
    else if (node.type === 'comment') line = `comment ${JSON.stringify(node.data)}`;
    else if (node.type === 'directive') line = `doctype ${JSON.stringify(node['x-name'] ?? '')}`;
    else if (isElement(node)) {
      const attrs = Object.keys(node.attribs).map(name => {
        const prefix = node['x-attribsPrefix']?.[name];
        return [prefix ? `${prefix}:${name}` : name, node.attribs[name]];
      });
      line = `${NAMESPACES[node.namespace] ?? 'other'} ${node.name} ${JSON.stringify(attrs)}`;
    } else throw new Error(`a node of type ${node.type}`);
    lines.push(`${depth} ${line}`);
    const children = node.children || [];
    for (let i = children.length - 1; i >= 0; i--) stack.push([children[i], depth + 1]);
  }
  return lines;
}

// ---------- start tags ----------

function openTags(html) {
  const tags = [];
  const parser = new Parser({
    onopentag(name, attribs, implied) {
      // `</p>` and `</br>` without a start tag make the parser report one: not a tag of the text
      if (implied) return;
      tags.push(JSON.stringify([name, ...Object.entries(attribs).flat()]));
    },
  });
  parser.end(html);
  return tags;
}

const TAG_TEXTS = [
  '', 'no tags', '<a>', '<a href="/perfume/x-1.html" title="X One">x</a>', '<A HREF="/perfume/y.html" TITLE="Y">y</A>', '<a title="a &amp; b &lt; c &copy d &copy; e &notit; f &amp= g &ampx h">',
  '<a title=\'single "q"\' href=/perfume/u.html>', '<a title = "spaced" href = "/perfume/s.html" >', '<a title="one" title="two" href="/perfume/d.html">', '<a title href>', '<a title= href>',
  '<a title="" href="">', '<a\ttitle="tab"\nhref="/perfume/t.html"\r>', '<a/title="slash" href="/perfume/sl.html">', '<a title="x"/>', '<a title="x" / >', '<a title="x"/ href="/perfume/after.html">',
  '<a title="unfinished', '<a title="x" href="/perfume/e.html"', '<a ', '<', '<a', 'a < b <a title="lt">', '<a title="gt > inside">', '<a title=un"quoted href=x>y>', '<a title=a=b c==d =e>',
  '<a "title"="q" \'x\'=y>', '<a title="x"href="/perfume/joined.html">', '<a title="&#65;&#x42;&#x80;&#0;&#xD800;&#x110000;&#9999999999;&#;&#x;&#xg;&#65x">',
  '<a title="&AMP;&AMP&Aacute&aacute;&NotEqualTilde;&nvlt;&bne;&lt&gt&quot&apos;&nbsp;&nbsp&bogus;&;&">', '<a title="caf&eacute; &eacutex &eacute= &eacute5 &eacute">', '<a title="x&amp">', '<a title="&">',
  '<a title=&amp;x&lt>', '<a title=\'&quot;&apos;\'>', '<!-- <a title="in comment" href="/perfume/c.html"> --><a title="after comment">', '<!--><a title="short comment">', '<!---><a title="dash comment">-->',
  '<!-- a -- b --!><a title="bang">--><a title="after">', '<!-- unclosed <a title="never">', '<!DOCTYPE html><a title="after doctype">', '<!x <a title="in declaration">><a title="after declaration">',
  '<?php echo "<a title=\'pi\'>"; ?><a title="after pi">', '<![CDATA[<a title="in cdata">]]><a title="after cdata">', '<![CDATA[ ]] ]]]><a title="cdata ends">', '<![CDAT<a title="not cdata">',
  '<script>var s = "<a title=\'in script\' href=\'/perfume/no.html\'>";</script><a title="after script">', '<script><a title="s1"></scrip><a title="s2"></script ><a title="s3">',
  '<SCRIPT><a title="upper"></SCRIPT><a title="after upper">', '<script src="x"/><a title="self closed script">', '<script></script x><a title="end with attrs">',
  '<style>a[title="<a title=x>"]{}</style><a title="after style">', '<style><a title="st"></styl></style><a title="st2">', '<title><a title="in title"></title><a title="after title">',
  '<title>&lt;/title&gt;<a title="still title"></title><a title="out">', '<textarea><a title="in textarea"></textarea><a title="after textarea">', '<xmp><a title="in xmp"></xmp><a title="after xmp">',
  '<tmp><a title="in tmp?"></tmp><a title="after tmp">', '<xyz><a title="in xyz"></xyz>', '<tt><a title="in tt"></tt>', '<table><a title="in table"></table>', '<section><a title="in section"></section>',
  '<span><a title="in span"></span>', '<strong><a title="in strong"></strong>', '<sty><a title="in sty"></sty>', '<scr><a title="in scr"></scr>', '<scripts><a title="in scripts"></scripts><a title="x"></script>',
  '<styles><a title="in styles"></styles>', '<titles><a title="in titles"></titles>', '<textareas><a title="in textareas"></textareas>', '<xmpx><a title="in xmpx"></xmpx>', '<te><a title="te">',
  '<ti><a title="ti">', '<x><a title="x">', '<xm><a title="xm">', '<svg><a title="in svg" xlink:href="/perfume/svg.html"></a><title><a title="svg title"></title></svg>',
  '<math><a title="in math"></math>', '<select><a title="in select"></select>', '<noscript><a title="in noscript" href="/perfume/n.html"></noscript>', '<iframe><a title="in iframe"></iframe>',
  '<plaintext><a title="in plaintext">', '<template><a title="in template"></template>', '</a title="end tag"><a title="start">', '</ a><a title="after odd end">', '</3 <a title="in special comment">><a title="y">',
  '</><a title="after empty end">', '</p><a title="after stray p">', '</br><a title="after stray br">', '<br/><a title="after br">', '<p><p><a title="p in p">', '<li><li><a title="li in li">',
  '<a title="é" href="/perfume/é.html">', '<a title="香水" href="/perfume/香水.html">', '<a title="🌸">', '<ÀB title="upper non-ascii"><İ x="dotted">', '<a TITLE="Upper Name" HrEf="/perfume/Case.html">',
  '<a title="nbsp is no space">', '<a title="x" href="y">', '<a\ftitle="form feed">', '<a\u000btitle="vertical tab">', '<a title="multi\nline\tvalue">', '<a title="x" title2="y" 3="z" _="u" :a="v" @b="w">',
  '<a title=x>y<a title=z/>', '<a title="x"><b><a title="nested"></a></b></a>', '<img alt="i" src="a.png"><input value="v" disabled><link rel="x" href="y"><meta content="c">',
  'text &amp; <b>bold</b> &lt;a title="escaped"&gt; <a title="real">', '<a title="1"><a title="2"><a title="3"></a></a></a>', '<a b="1" c=\'2\' d=3 e f="" g=\'\' h= i>', '<a b=">" c=\'>\' d=">', '<a b=\'"\' c="\'">',
  '<a b="1"c="2"d="3">', '<a b=1c=2>', '<a b =1 c= 2 d = 3>', '<a b\n=\n"1">', '<a =b>', '<a ==>', '<a b="1" =>', '<a / / b>', '<a//b>', '<a b/c>', '<a b/ c>', '<a b=c/>', '<a b=c/ d>', '<a b="c"/d>',
  '<DIV CLASS="X"><Span Id="Y">', '<h1 class="title">T</h1><h2>U</h2>', '<a-b c-d="e"><a:b c:d="e"><a.b c.d="e"><a_b c_d="e">', '<a1 b2="c">', '<1a title="not a tag"><a title="tag">',
  '< a title="not a tag"><a title="tag">', '<-a><_a><a title="t">', '<a title="x">﻿<a title="y">', '﻿<a title="bom">', '<a title="x\u0000y">', '<a\u0000b title="nul in name">',
];

function randomTagText(rnd) {
  const PIECES = [
    '<', '>', '/', '=', '"', "'", ' ', '\n', '\t', '!', '-', '--', '?', '&', ';', '#', 'a', 'b', 'title', 'href', 'script', 'style', 'textarea', 'xmp', 'x', 't', 's', 'e', 'm', 'p', 'c', 'i', 'A', 'TITLE', '<a ', '<a title="',
    '<a href="/perfume/', '</a>', '</', '<!--', '-->', '<![CDATA[', ']]>', '<script>', '</script>', '<style>', '</style>', '<title>', '</title>', '<textarea>', '</textarea>', '<xmp>', '</xmp>', '&amp;', '&amp', '&lt', '&#65;',
    '&#x41', '&eacute', '&notit;', 'é', '香', ' title=', ' href=', '<br/>', '<b>', '</b>', '<!', '<?', '[', ']', 'CDATA', '<SCRIPT>', '</SCRIPT>', '<sty', '<scr', '<ti', '<te', '<xm', '</s', '</t', '</x',
  ];
  let out = '';
  const count = 1 + rnd.int(40);
  for (let i = 0; i < count; i++) out += rnd.pick(PIECES);
  return out;
}

// ---------- the files ----------

function write(name, cases) {
  fs.mkdirSync(OUT, { recursive: true });
  fs.writeFileSync(path.join(OUT, name), `${JSON.stringify(cases, null, 1)}\n`);
  console.log(`${name}: ${cases.length}`);
}

function main() {
  const pages = [];
  for (const [name, html] of [...PAGES, ...SELECTS]) {
    pages.push({ name: name.replace(/ #$/, ''), html, fragment: false });
    if (name.endsWith('#')) pages.push({ name: `${name.replace(/ #$/, '')} (fragment)`, html, fragment: true });
  }
  for (const [name, html] of FRAGMENTS) pages.push({ name, html, fragment: true });
  const whole = randomPages(20261206 + SEED, 400 * SCALE).map(([name, html]) => ({ name, html, fragment: false }));
  const parts = randomPages(424242 + SEED, 150 * SCALE).map(([name, html]) => ({ name: `${name} (fragment)`, html, fragment: true }));
  const randoms = [...whole, ...parts];

  // 1. The tree, and the tree written out again
  write(
    'trees.json',
    [...pages, ...randoms].map(({ name, html, fragment }) => {
      const tree$ = load(html, fragment);
      return { input: { name, html, fragment }, output: { tree: tree(tree$), text: load(html, fragment).text(), html: load(html, fragment).html() } };
    }),
  );

  // 2. Chains of calls. Every chain is run; those with something to say are kept (an
  // element found, a text, a refusal), of the rest a few
  const rnd = random(77 + SEED);
  const queries = [];
  const telling = answer => !(answer === '' || answer === 0 || answer === false || answer === null || (Array.isArray(answer) && answer.length === 0));
  const CONTEXTS = ['div', 'li', 'ul', 'p', 'b', 'i', 'span', 'a', '#s', '#s > b', '#l', 'li.i', 'body', 'html', 'template', 'svg', 'tr', 'td', '.name', '.col', 'h1', '[itemscope]', '*', 'div, li', 'li li', 'select', 'option', 'input', 'form', 'script', 'title'];
  const INNER = ['*', 'b', 'i', 'li', 'span', 'a', 'p', 'div', '.x', '.i', '.a', 'li li', 'ul > li', 'b + b', 'b ~ i', 'div b', 'div > b', 'li > ul > li', 'ul li', 'span span', 'body div', 'html body *', 'body > div', ':first-child', ':nth-child(2)', 'li:not(.first)', ':has(b)', 'div:has(> b)', '[class]', '[itemprop]', 'td', 'tr > td', 'option', 'p, b', '.label_a', 'span, script, style', '.tv', 'li:first-child', 'a[href*="/Perfumes/"]', 'i + b', 'ul', 'li ~ li', 'div + div b', 'template p', ':empty', ':not(b)'];
  const MOVES = ['children', 'contents', 'parent', 'parents', 'next', 'prev', 'nextAll', 'prevAll', 'siblings', 'first', 'last', 'eq 0', 'eq 1', 'eq -1', 'eq 5', 'eq -9', 'slice 0 2', 'slice 1 3', 'slice 2 100', 'slice 0 0', 'contents => texts'];
  const ENDS = ['text', 'html', 'outer', 'len', 'names', 'attr class', 'attr id', 'attr href', 'attr value', 'attr checked', 'attr hidden', 'attr disabled', 'attr title', 'attr selected', 'attr type', 'attr 0', 'hasClass a', 'hasClass x', 'hasClass a b', 'hasClass', 'hasClass i', 'each'];
  const ATTR_NAMES = ['class', 'id', 'href', 'title', 'value', 'checked', 'hidden', 'disabled', 'selected', 'type', 'xlink:href', 'viewbox', 'viewBox', 'A', 'a', '0', 'style', 'async', 'open', 'multiple', 'readonly', 'required', 'autofocus', 'autoplay', 'controls', 'defer', 'loop', 'scoped'];
  const answered = (page, chains, most) => {
    let list = [...new Set(chains)].map(chain => [chain, run(page.html, page.fragment, chain)]);
    if (SCALE > 1) return list;
    list = list.filter(([, answer]) => telling(answer) || rnd.chance(0.03));
    // Too many: a sample, in the order they were made
    if (list.length > most) {
      const keep = new Set();
      while (keep.size < most) keep.add(rnd.int(list.length));
      list = list.filter((_, at) => keep.has(at));
    }
    return list;
  };
  const add = (page, list) => queries.push({ input: { name: page.name, html: page.html, fragment: page.fragment, chains: list.map(([chain]) => chain) }, output: list.map(([, answer]) => answer) });
  // What a selector's text may be does not depend on the page
  // (cheerio gives some of these a meaning of its own: those are for the Rust tests to refuse)
  const refusals = REFUSED.map(selector => [`$ ${selector} => ids`, run(pages[3].html, false, `$ ${selector} => ids`)]);
  console.log(`  read by cheerio though malformed: ${JSON.stringify(refusals.filter(([, answer]) => !answer.refused).map(([chain]) => chain.slice(2, -7)))}`);
  add(pages[3], refusals.filter(([, answer]) => answer.refused));
  for (const page of pages) {
    // (its answers are as long as it is deep: the tree and 'deep 30' say as much)
    if (page.name === 'deep') continue;
    const selected = answered(page, SELECTORS.map(selector => `$ ${selector} => ids`), 1000);
    const chains = [];
    for (const context of CONTEXTS) {
      // Only where there is something to start from
      if (run(page.html, page.fragment, `$ ${context} => len`) === 0) continue;
      for (const inner of INNER) {
        chains.push(`$ ${context} => find ${inner} => ids`);
        chains.push(`$ ${context} => filter ${inner} => ids`);
        chains.push(`$ ${context} => not ${inner} => ids`);
        chains.push(`$ ${context} => closest ${inner} => ids`);
        chains.push(`$ ${context} => is ${inner}`);
        chains.push(`$ ${context} => has ${inner} => ids`);
        chains.push(`$ ${context} => first => without ${inner}`);
        chains.push(`$ ${context} => contents => not ${inner} => ids`);
        chains.push(`$ ${context} => first => find ${inner} => ids`);
        chains.push(`$ ${context} => last => find ${inner} => first => ids`);
      }
      for (const move of MOVES) {
        chains.push(`$ ${context} => ${move} => ids`);
        chains.push(`$ ${context} => first => ${move} => ids`);
        chains.push(`$ ${context} => ${move} => ${rnd.pick(MOVES)} => ids`);
        chains.push(`$ ${context} => ${move} => find ${rnd.pick(INNER)} => ids`);
        chains.push(`$ ${context} => ${move} => ${rnd.pick(ENDS)}`);
      }
      for (const end of ENDS) {
        chains.push(`$ ${context} => ${end}`);
        chains.push(`$ ${context} => first => ${end}`);
      }
      chains.push(`$ ${context} => contents => data`);
      chains.push(`$ ${context} => contents => closest ${rnd.pick(CONTEXTS)} => ids`);
      chains.push(`$ ${context} => find * => parents => ids`);
      chains.push(`$ ${context} => children => siblings => ids`);
    }
    for (const name of ATTR_NAMES) chains.push(`$ [${name.replace(':', '\\:')}] => first => attr ${name}`);
    for (const end of ENDS) chains.push(`root => ${end}`);
    for (const move of MOVES) chains.push(`root => ${move} => ids`);
    for (const inner of INNER) chains.push(`root => find ${inner} => ids`);
    chains.push('root => contents => contents => ids', '$ template => contents => ids', '$ template => contents => contents => ids', '$ template => children => ids', '$ template => find * => ids');
    chains.push('$ template => contents => find p => ids', '$ template => contents => children => ids', '$ template * => ids', '$ template => first => html', '$ template => first => outer', '$ template => text');
    add(page, [...selected, ...answered(page, chains, 150)]);
  }
  // Random pages: selectors made of what stands in them
  const PARTS = ['div', 'span', 'p', 'a', 'b', 'i', 'li', 'td', 'tr', 'table', 'ul', '*', '.a', '.b', '.c', '.name', '.col', '.fa', '.x', '.Big', '[class]', '[id]', '[href]', '[title]', '[itemprop]', '[hidden]', '[class~=a]', '[class*=a]', '[href^="/P"]', '[type=text]', '[value=""]', '[lang|=en]', ':first-child', ':last-child', ':only-child', ':empty', ':nth-child(2)', ':nth-child(odd)', ':nth-last-child(2)', ':first-of-type', ':nth-of-type(2n)', ':not(.a)', ':not(div)', ':has(span)', ':has(> b)', ':is(b, i, .a)', 'svg', 'g', 'template', 'script', 'body', 'html', 'head', 'title', 'x-el', 'img', 'input', 'form', 'font', 'em', 'h1', 'section', 'math', 'mi', 'foreignObject', 'pre'];
  const JOINS = [' ', ' ', ' ', ' > ', ' > ', ' + ', ' ~ ', ''];
  const randomSelector = () => {
    const alternatives = [];
    for (let n = rnd.chance(0.15) ? 2 : 1; n > 0; n--) {
      let out = rnd.pick(PARTS);
      for (let more = rnd.int(4); more > 0; more--) {
        const join = rnd.pick(JOINS);
        let part = rnd.pick(PARTS);
        // A tag or `*` cannot follow another part without something between
        while (join === '' && /^[a-z*]/.test(part)) part = rnd.pick(PARTS);
        out += join + part;
      }
      alternatives.push(out);
    }
    return alternatives.join(', ');
  };
  for (const page of [...whole.slice(0, 160 * SCALE), ...parts.slice(0, 60 * SCALE)]) {
    const chains = [];
    for (let i = 0; i < 60; i++) chains.push(`$ ${randomSelector()} => ids`);
    for (let i = 0; i < 20; i++) chains.push(`$ ${rnd.pick(SELECTORS)} => ids`);
    for (let i = 0; i < 30; i++) {
      const context = rnd.pick(['div', 'span', 'p', 'a', 'b', 'li', 'td', 'table', 'body', 'html', '.a', '.b', '[class]', '*', 'template', 'svg']);
      chains.push(`$ ${context} => find ${rnd.chance(0.5) ? randomSelector() : rnd.pick(INNER)} => ids`);
      chains.push(`$ ${context} => ${rnd.pick(MOVES)} => ids`);
      chains.push(`$ ${context} => ${rnd.pick(MOVES)} => ${rnd.pick(MOVES)} => ${rnd.pick(ENDS)}`);
      chains.push(`$ ${context} => ${rnd.pick(['filter', 'not', 'closest', 'has'])} ${randomSelector()} => ids`);
      chains.push(`$ ${context} => first => without ${randomSelector()}`);
      chains.push(`$ ${context} => ${rnd.pick(ENDS)}`);
      chains.push(`$ ${context} => eq ${rnd.int(6)} => ${rnd.pick(ENDS)}`);
    }
    add(page, answered(page, chains, 40));
  }
  write('queries.json', queries);
  console.log(`  chains: ${queries.reduce((sum, query) => sum + query.input.chains.length, 0)}`);

  // 3. Start tags, read as a stream
  const tagRnd = random(9 + SEED);
  const texts = [...TAG_TEXTS, ...pages.map(page => page.html), ...whole.slice(0, 150 * SCALE).map(page => page.html)];
  for (let i = 0; i < 1500 * SCALE; i++) texts.push(randomTagText(tagRnd));
  write('tags.json', [...new Set(texts)].map(html => ({ input: html, output: openTags(html) })));
}

main();
