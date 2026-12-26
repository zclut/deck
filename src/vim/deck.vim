" Written by deck, and loaded in every vim it opens, next to your own
" config: saving by itself and colors for more languages (Settings, Editor).
if exists('g:loaded_deck') || !has('autocmd') || !has('timers')
  finish
endif
let g:loaded_deck = 1
let s:cpo = &cpo
set cpo&vim
let s:dir = expand('<sfile>:p:h')
" The mouse codes that lose no steps and reach past column 223.
if has('mouse_sgr') && &term =~# '^xterm'
  set ttymouse=sgr
endif

" ── saving by itself ──
" Looked up each time: it can be switched with files open.
function! s:On() abort
  return filereadable(s:dir . '/autosave')
endfunction

function! s:Stamp() abort
  let f = expand('%:p')
  return [getftime(f), getfsize(f)]
endfunction

function! s:Later() abort
  if exists('s:timer')
    call timer_stop(s:timer)
    unlet s:timer
  endif
  if &modified && s:On()
    let s:timer = timer_start(1000, function('s:Save'))
  endif
endfunction

function! s:Save(...) abort
  if !&modified || &readonly || !&modifiable || &buftype !=# '' || expand('%') ==# '' || !s:On()
    return
  endif
  " Changed by something else meanwhile: never over it, :w asks.
  if get(b:, 'deck_stamp', []) != s:Stamp()
    return
  endif
  silent! update
  redrawstatus
endfunction

augroup deck_autosave
  autocmd!
  autocmd BufReadPost,BufNewFile,BufWritePost,FileChangedShellPost * let b:deck_stamp = s:Stamp()
  autocmd TextChanged,TextChangedI,InsertLeave,BufEnter * call s:Later()
  if exists('##TextChangedP')
    autocmd TextChangedP * call s:Later()
  endif
augroup END

" ── colors ──
" Your own syntax files (syntax/) first; deck's only where vim has none.
let &runtimepath = escape(s:dir, '\,') . ',' . &runtimepath . ',' . escape(s:dir . '/more', '\,')

" The file `filetypes`: an ending or a whole name, and the language.
function! s:Mine() abort
  let f = s:dir . '/filetypes'
  if !filereadable(f)
    return
  endif
  let name = tolower(expand('<afile>:t'))
  for line in readfile(f)
    let w = split(line)
    if len(w) == 2 && w[1] =~# '^[A-Za-z0-9_-]\+$' && (name ==# w[0] || name[-len(w[0]) - 1 :] ==# '.' . w[0])
      execute 'setfiletype ' . w[1]
      return
    endif
  endfor
endfunction

" Before vim's own detection, which leaves alone what already has a type.
augroup deck_filetypes
  autocmd!
  autocmd BufNewFile,BufRead * call s:Mine()
  autocmd BufNewFile,BufRead *.mdx setfiletype mdx
  autocmd BufNewFile,BufRead *.svelte setfiletype svelte
  autocmd BufNewFile,BufRead *.prisma setfiletype prisma
  autocmd BufNewFile,BufRead *.wgsl setfiletype wgsl
  autocmd BufNewFile,BufRead *.ex,*.exs setfiletype elixir
  autocmd BufNewFile,BufRead *.ejs,*.hbs,*.handlebars setfiletype html
  autocmd BufNewFile,BufRead *.njk,*.twig setfiletype jinja
  autocmd BufNewFile,BufRead .env,.env.* setfiletype sh
augroup END

" ── theme ──
" The file `theme`: a colorscheme's name, or "own" for your colors. Without
" it, One Dark Pro Darker if you have no config of your own.
function! s:Theme(...) abort
  let f = s:dir . '/theme'
  let name = filereadable(f) ? get(readfile(f, '', 1), 0, '') : get(g:, 'deck_default_theme', '')
  if name ==# 'own'
    let name = ''
  endif
  if name !~# '^[A-Za-z0-9_-]*$' || name ==# get(s:, 'theme', '')
    return
  endif
  if !exists('s:before')
    let s:before = [get(g:, 'colors_name', 'default'), &termguicolors, &background]
  endif
  let s:theme = name
  if name ==# ''
    let &termguicolors = s:before[1]
    let &background = s:before[2]
    execute 'silent! colorscheme ' . s:before[0]
    if s:before[0] ==# 'default'
      highlight LineNr ctermfg=8
    endif
  else
    let &termguicolors = 1
    execute 'silent! colorscheme ' . name
  endif
  redraw!
endfunction

augroup deck_theme
  autocmd!
  " After your config, then looked at again: it changes with vim open.
  autocmd VimEnter * call s:Theme() | call timer_start(1500, function('s:Theme'), {'repeat': -1})
augroup END

let &cpo = s:cpo
unlet s:cpo
