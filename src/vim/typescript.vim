" Instead of vim's own TypeScript and JavaScript: they tell few things apart
" and, in TypeScript, common lines like `a.reduce((sum, x) => …)` take so long
" that vim switches the colors off ('redrawtime' exceeded). A syntax file of
" yours, or of a plugin, is left as it is.
let s:lang = expand('<sfile>:t:r')
if stridx(get(globpath(&runtimepath, 'syntax/' . s:lang . '.vim', 0, 1), 0, ''), $VIMRUNTIME) != 0
  finish
endif
syntax clear
let g:deck_code = {'top': 1, 'jsx': s:lang !=# 'typescript'}
runtime syntax/deck/code.vim
let b:current_syntax = s:lang
