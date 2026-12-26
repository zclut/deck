" Added to vim's own Rust, Python, Go, CSS, JSON and HTML: names, calls and
" types that they leave without color.
let s:lang = expand('<sfile>:t:r')
if s:lang ==# 'css'
  syntax match deckCssVar /--[A-Za-z0-9_-]\+/ containedin=cssCustomProp,cssAttrRegion,cssFunction,cssDefinition,cssMediaBlock contained
  finish
elseif s:lang ==# 'json'
  syntax region jsonString oneline start=/"/ skip=/\\\\\|\\"/ end=/"/ contains=jsonEscape
  syntax match jsonKeyword /"\%([^"\\]\|\\.\)*"\ze\s*:/
  finish
elseif s:lang ==# 'html'
  syntax match htmlArg contained containedin=htmlTag /\<data-[-A-Za-z0-9_:.]*/
  syntax match htmlArg contained containedin=htmlTag /\<[A-Za-z_][-A-Za-z0-9_:.]*\ze=/
  finish
endif
highlight default link deckFn Function
highlight default link deckType Type
highlight default link deckNum Number
highlight default link deckOp Operator
if s:lang ==# 'python'
  syntax match deckVar /\<\h\w*\ze=[^=]/
else
  syntax match deckVar /\<\h\w*\>\%(["'!]\|#\+"\|::\|<\)\@!/
endif
if s:lang ==# 'python'
  syntax match deckOp /[-+*\/%&|^=<>!]\+/
  syntax match deckType /\<\u\w*\>["']\@!/
  syntax match deckObj /\%(\<class\s\+\)\@<=\h\w*/
  syntax match deckObj /\<\%(self\|cls\)\>/
  syntax match deckNum /\<\u[A-Z0-9_]\+\>["']\@!/
  syntax keyword deckNum True False None
  syntax match deckFn /\<\h\w*\ze(/
elseif s:lang ==# 'go'
  syntax keyword goStatement import
  syntax match deckOp /:=\|[-+*\/%&|^=<>!]\+/ contains=goComment
  syntax region goComment start=+//+ end=+$+ contains=goTodo,@Spell
  syntax region goComment start=+/\*+ end=+\*/+ contains=goTodo,@Spell
  syntax match deckType /\%(\<\%(type\|package\)\s\+\)\@<=\h\w*/
  syntax match deckType /[*\])]\@<=\u\w*\>(\@!/
  syntax match deckFn /\<\h\w*\ze(/
elseif s:lang ==# 'rust'
  syntax keyword rustKeyword for
  syntax match deckType /\<\u\w*\>/
  syntax match deckNum /\<\u[A-Z0-9_]\+\>/
  syntax match deckFn /\<\h\w*\ze\%(::<[^()]*>\)\?(/
  syntax match deckType /\<\u\w*\ze(/
  syntax match deckPunct /[&*]\+\%(\h\|\[\|(\)\@=/
endif
