" Vim filetype plugin
" Language:    %Text (ModText)
" Maintainer:  The ModText Authors
" URL:         https://github.com/modtext/modtext
" License:     MIT OR Apache-2.0

if exists('b:did_ftplugin')
  finish
endif
let b:did_ftplugin = 1

let s:cpo_save = &cpo
set cpo&vim

" A line which begins with a semicolon is a comment.
setlocal comments=:;
setlocal commentstring=;\ %s

" Wrap text as it is typed, and know a list item when reformatting one: its marker is a
" number, a letter or up to three symbols, then a closing parenthesis.
setlocal formatoptions+=tcqln formatoptions-=o
setlocal formatlistpat=^\\s*\\%(\\d\\+\\\|\\a\\\|\\%(\\\\\\=[^[:alnum:][:space:])]\\)\\{1,3}\\))\\s\\+

" Names of processors may hold hyphens.
setlocal iskeyword+=-

" Indentation under a list item is meaningful, so tabs would only confuse it.
setlocal expandtab

let b:undo_ftplugin = 'setlocal comments< commentstring< formatoptions< formatlistpat< iskeyword< expandtab<'

if exists('loaded_matchit') && !exists('b:match_words')
  let b:match_words = '{:},\[:\]'
  let b:undo_ftplugin .= ' | unlet! b:match_words'
endif

let &cpo = s:cpo_save
unlet s:cpo_save
