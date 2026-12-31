# Completions of freight for bash 3.2 and later.
_freight() {
  local cur="${COMP_WORDS[COMP_CWORD]}" before="" words="" kind=words place line
  COMPREPLY=()
  if ((COMP_CWORD == 1)); then
    COMPREPLY=($(compgen -W "devices ls pull push import pair help --help --version" -- "$cur"))
    return
  fi
  ((COMP_CWORD == 0)) || before="${COMP_WORDS[COMP_CWORD - 1]}"
  # "--option=value" is one word for bash 3.2, and three for later versions.
  if [[ $cur == --*=* ]]; then
    before="${cur%%=*}" cur="${cur#*=}"
  elif [[ $cur == "=" ]]; then
    cur=""
  elif [[ $before == "=" ]]; then
    before="${COMP_WORDS[COMP_CWORD - 2]}"
  fi
  # After "--", everything is a path.
  for ((place = 2; place < COMP_CWORD; place++)); do
    [[ ${COMP_WORDS[place]} != "--" ]] || return
  done
  case "${COMP_WORDS[1]} $before" in
    "pull --on-conflict") words="skip replace keep-both" ;;
    "push --on-conflict") words="skip replace keep-both" ;;
    "import --to") kind=folders ;;
    "import --phone") return ;;
    "import --same-phone") return ;;
    "help "*) words="devices ls pull push import pair help" ;;
    *)
      [[ $cur == -* ]] || return
      case "${COMP_WORDS[1]}" in
    devices) words="--json --wait --help" ;;
    ls) words="--json --wait --help" ;;
    pull) words="--on-conflict --dry-run --json --wait --help" ;;
    push) words="--on-conflict --dry-run --json --wait --help" ;;
    import) words="--to --phone --by-day --same-phone --dry-run --json --wait --help" ;;
    pair) words="--address --help" ;;
      esac
      ;;
  esac
  if [[ $kind == folders ]]; then
    # bash itself understands quotes, "\" and "~" better.
    [[ $cur != *[\"\'\\~]* ]] || return
    while IFS= read -r line; do COMPREPLY+=("$line"); done < <(compgen -d -- "$cur")
  else
    COMPREPLY=($(compgen -W "$words" -- "$cur"))
  fi
}
complete -o default -o filenames -F _freight freight
