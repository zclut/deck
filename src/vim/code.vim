" TypeScript and JavaScript, colored as VS Code does: calls, properties,
" objects and types apart, and brackets by how deep they are. Shared by the
" syntaxes of deck that hold code. The caller sets:
"   s:top   1 when the whole file is code, 0 when it is inside something
"   s:jsx   1 to color <Tags> in the code
let s:in = g:deck_code.top ? '' : ' contained'
let s:jsx = g:deck_code.jsx
let s:id = '[A-Za-z_$\u00c0-\uffff][A-Za-z0-9_$\u00c0-\uffff]*'
syntax iskeyword @,48-57,_,192-255,$

function! s:M(group, pattern, ...) abort
  execute 'syntax match ' . a:group . s:in . ' /' . a:pattern . '/ ' . (a:0 ? a:1 : '')
endfunction
function! s:K(group, words) abort
  execute 'syntax keyword ' . a:group . s:in . ' ' . a:words
endfunction

" Names. Of two that match at a place, vim takes the one defined last.
call s:M('deckVar', '\K\k*')
call s:M('deckObj', '\K\k*\ze\s*?\?\.\s*[A-Za-z_$#]')
call s:M('deckType', '\<\u\k*\>\ze\s*?\?\.\s*[A-Za-z_$#]')
call s:M('deckObj', '\%(\<const\s\+\)\@<=\K\k*')
call s:M('deckType', '\%(\K\s*?\?[:|&]\s*\|)\s*:\s*\|[|&<]\s*\|\<\%(as\|is\|new\|extends\|implements\|satisfies\|keyof\)\s\+\|\K<\K\k*,\s*\)\@<=\u\k*\>\%(\s*(\)\@!')
call s:M('deckType', '\%(\%(\K\|)\)\s*?\?:\s*\|[|&<,]\s*\|\<\%(as\|is\|extends\)\s\+\|=\s*\)\@<=\<\%(string\|number\|boolean\|void\|any\|unknown\|never\|object\|bigint\|symbol\)\>')
call s:M('deckFn', '#\?\K\k*\ze\s*\%(?\.\)\?(')
call s:M('deckFn', '\K\k*\ze<[A-Za-z_][^<>()=;]*\%(<[^<>()]*>[^<>()]*\)\?>(')
call s:M('deckFn', '\K\k*\ze\s*\%(:[^=;(){}]\+\)\?=\s*\%(async\s*\)\?\%(function\>\|\K\k*\s*=>\|([^()]*\%(([^()]*)[^()]*\)*)\s*\%(:[^=;{}()]\+\)\?=>\)')
call s:M('deckObj', '\<[A-Z][A-Z0-9_]\+\>')
call s:M('deckObj', '\%(\<const\s*[\[{][^\]}=]*\)\@<=\K\k*\ze\s*[],}=]')
call s:M('deckVar', '\%([{,(]\s*\|^\s*\)\@<=\K\k*\ze\s*?\?:[^:]')
call s:M('deckFn', '\K\k*\ze?\?:\s*([^()]*\%(([^()]*)[^()]*\)*)\s*\%(:[^=;{}()]\+\)\?=>')
call s:M('deckFn', '\K\k*\ze?(')
call s:M('deckType', '\%(\<\%(class\|interface\|enum\|type\|namespace\)\s\+\)\@<=\K\k*')

" Words of the language, never after a dot or as a key.
for s:w in [
      \ ['deckKw', 'import export from as default if else for while do switch case break continue return throw try catch finally with yield await async function class extends implements interface enum namespace constructor declare abstract public private protected readonly static const let var new delete typeof instanceof in of void keyof infer is asserts satisfies debugger override accessor'],
      \ ['deckNum', 'true false null undefined NaN Infinity'],
      \ ['deckType', 'this super arguments module exports'],
      \ ]
  call s:M(s:w[0], '\%(\%(^\|[^.]\)\.\)\@<!\<\%(' . join(split(s:w[1]), '\|') . '\)\>\%(?\?:\%(\s\|$\)\)\@!')
endfor
call s:M('deckType', '\%(\%(\K\|)\)?\?:\s*\|\w\s*|\s*\|=>\s*\|\k<\)\@<=\<\%(void\|null\|undefined\)\>\ze\s*\%([;,)>|=]\|$\)')
call s:M('deckKw', '\<\%(type\|get\|set\)\>\ze\s\+[A-Za-z_${*\[]')
call s:M('deckKw', '\<default\ze\s*:')

" Numbers, signs and strings.
call s:M('deckNum', '\<\%(0[xX][0-9a-fA-F_]\+\|0[bBoO][0-7_]\+\|\d[0-9_]*\%(\.\d\+\)\?\%([eE][+-]\?\d\+\)\?\)n\?\>')
call s:M('deckPunct', '[;,.:]')
call s:M('deckOp', '[-+*%&|^!=<>~]\+\|?\+\|\/=\?')
call s:M('deckPunct', '?\?\.\ze\K')
call s:M('deckKw', '=>')
call s:M('deckPunct', '\.\.\.')
" `a ? b : c`, and the `?:` of what may be missing.
call s:M('deckKw', '\s\@<=[?:]\_s\@=')
call s:M('deckKw', '\k\@<=?:')
" <The kinds> a type takes.
call s:M('deckPunct', '\k\@<=<\ze[^<>()=;]*\%(<[^<>]*>[^<>()=;]*\)*>')
call s:M('deckPunct', '\%(<[^<>()=;&]*[A-Za-z0-9_\]>]\)\@<=>\+')
execute 'syntax match deckEsc contained /\\\%(x\x\{2}\|u\x\{4}\|u{\x\+}\|.\)/'
execute 'syntax region deckStr' . s:in . ' start=/"/ skip=/\\./ end=/"\|$/ contains=deckEsc,@Spell'
execute "syntax region deckStr" . s:in . " start=/'/ skip=/\\\\./ end=/'\\|$/ contains=deckEsc,@Spell"
execute 'syntax region deckStr' . s:in . ' start=/`/ skip=/\\./ end=/`/ contains=deckEsc,deckInStr,@Spell'
syntax region deckInStr contained matchgroup=deckKw start=/${/ end=/}/ contains=@deckCode,deckP1
execute 'syntax region deckRe' . s:in . ' start=+\%(\%(^\|[(,=:\[!&|?{};>]\|\<return\)\s*\)\@<=/[/*]\@!+ skip=+\\.\|\[\%(\\.\|[^]\\]\)*\]+ end=+/[a-z]*+ end=+$+ oneline'
execute 'syntax match deckCom' . s:in . ' +//.*+ contains=deckTodo,@Spell'
execute 'syntax region deckCom' . s:in . ' start=+/\*+ end=+\*/+ contains=deckTodo,@Spell'
syntax keyword deckTodo contained TODO FIXME XXX
call s:M('deckDeco', '@\K[0-9A-Za-z_.]*')
if g:deck_code.top
  syntax match deckCom /\%^#!.*/
endif

" Brackets: three colors, by depth.
for s:n in [1, 2, 3]
  for [s:a, s:z] in [['(', ')'], ['{', '}'], ['\[', '\]']]
    execute 'syntax region deckP' . s:n . (s:n == 1 ? s:in : ' contained') . ' matchgroup=deckB' . s:n
          \ . ' start=/' . s:a . '/ end=/' . s:z . '/ contains=@deckCode,deckP' . (s:n % 3 + 1)
  endfor
endfor

syntax cluster deckCode contains=deckVar,deckObj,deckType,deckFn,deckKw,deckNum,deckPunct,deckOp,deckStr,deckRe,deckCom,deckDeco
if s:jsx
  " A tag, not a `<` of the code: after a sign or a line's start. What
  " follows one is text until the next < or {, unless it looks like code.
  execute 'syntax region deckJsx' . s:in . ' matchgroup=deckPunct start=+\%(\%(^\|[(,=:?&|>{}\[]\|\<return\|\<default\)\s*\)\@<=</\?\ze\%(\K\|>\)+ end=+/\?>+ contains=@deckInTag nextgroup=deckText skipnl skipempty'
  syntax region deckJsxIn contained matchgroup=deckPunct start=+</\?\ze\%(\K\|>\)+ end=+/\?>+ contains=@deckInTag nextgroup=deckText skipnl skipempty
  syntax match deckText contained +\%(\_s*\%([]);,}:?&|]\|\K\k*\s*[=(:]\|//\|/\*\)\)\@!\_[^<{]\+\ze[<{]+ contains=deckEntity nextgroup=deckJsxIn,deckJsxCode
  syntax match deckText contained +\_s*\ze[<{]+ nextgroup=deckJsxIn,deckJsxCode
  syntax region deckJsxCode contained matchgroup=deckKw start=/{/ end=/}/ contains=@deckCode,deckP1 nextgroup=deckText,deckJsxIn,deckJsxCode skipnl skipempty
  syntax cluster deckCode add=deckJsx
endif
syntax match deckEntity contained /&#\?\w\+;/
syntax match deckAttr contained /[A-Za-z_@:][-A-Za-z0-9_:.@|]*/
syntax match deckTag contained +\%(</\?\)\@<=\l[-A-Za-z0-9.:]*+
syntax match deckTagUp contained +\%(</\?\)\@<=\u[-A-Za-z0-9.:]*+
syntax match deckEq contained /=/
syntax region deckAttrStr contained start=/"/ end=/"/ contains=deckEntity
syntax region deckAttrStr contained start=/'/ end=/'/ contains=deckEntity
syntax region deckAttrStr contained start=/`/ skip=/\\./ end=/`/ contains=deckInStr
syntax region deckTagCode contained matchgroup=deckKw start=/{/ end=/}/ contains=@deckCode,deckP1
syntax cluster deckInTag contains=deckAttr,deckTag,deckTagUp,deckEq,deckAttrStr,deckTagCode,deckCom

highlight default link deckEq deckPunct
highlight default link deckKw Statement
highlight default link deckFn Function
highlight default link deckType Type
highlight default link deckNum Number
highlight default link deckOp Operator
highlight default link deckStr String
highlight default link deckAttrStr String
highlight default link deckEsc Special
highlight default link deckEntity Special
highlight default link deckRe String
highlight default link deckCom Comment
highlight default link deckTodo Todo
highlight default link deckDeco PreProc
highlight default link deckTag Statement
highlight default link deckTagUp Type
highlight default link deckAttr Type
syntax sync fromstart
delfunction s:M
delfunction s:K
