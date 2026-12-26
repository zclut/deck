" Astro and Svelte: HTML with code in {braces}, in scripts and, in Astro,
" between the --- of its start.
let s:lang = expand('<sfile>:t:r')
let s:first = get(globpath(&runtimepath, 'syntax/' . s:lang . '.vim', 0, 1), 0, '')
if stridx(s:first, $VIMRUNTIME) != 0 && s:first !=# expand('<sfile>')
  finish
endif
syntax clear
let g:deck_code = {'top': 0, 'jsx': 1}
runtime syntax/deck/code.vim
syntax include @deckCss syntax/css.vim
unlet! b:current_syntax

syntax spell toplevel
syntax region deckMarkup matchgroup=deckPunct start=+</\?\ze\%(\a\|>\)+ end=+/\?>+ contains=@deckInTag
syntax region deckBlock matchgroup=deckKw start=/{/ end=/}/ contains=@deckCode,deckP1
syntax match deckEntity /&#\?\w\+;/
syntax region deckCom start=/<!--/ end=/-->/ contains=deckTodo,@Spell
if s:lang ==# 'svelte'
  syntax match deckKw contained containedin=deckBlock +{\@<=[#:/@]\%(if\|else if\|else\|each\|await\|then\|catch\|key\|snippet\|render\|html\|const\|debug\)\>+
endif
" The tag itself, then what it holds.
syntax region deckScript matchgroup=deckPunct start=+<\zescript\>[^>]*>+ end=+</\zescript>+ keepend contains=deckOpen,@deckCode,deckP1
syntax region deckStyle matchgroup=deckPunct start=+<\zestyle\>[^>]*>+ end=+</\zestyle>+ keepend contains=deckOpen,@deckCss
syntax match deckOpen contained +<\@<=\%(script\|style\)\>[^>]*>+ contains=deckAttr,deckAttrStr,deckEq,deckTag
syntax match deckClose +\%(</\)\@<=\%(script\|style\)>+ contains=deckTag
if s:lang ==# 'astro'
  syntax region deckFront matchgroup=deckCom start=/\%^\_s*---\s*$/ end=/^---\s*$/ contains=@deckCode,deckP1
endif
syntax sync fromstart
let b:current_syntax = s:lang
