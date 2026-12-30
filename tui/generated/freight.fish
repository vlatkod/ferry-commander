# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_freight_global_optspecs
    string join \n h/help V/version
end

function __fish_freight_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_freight_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_freight_using_subcommand
    set -l cmd (__fish_freight_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c freight -n "__fish_freight_needs_command" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c freight -n "__fish_freight_needs_command" -s V -l version -d 'Print version'
complete -c freight -n "__fish_freight_needs_command" -f -a "devices" -d 'List connected phones with their storages and free space'
complete -c freight -n "__fish_freight_needs_command" -f -a "ls" -d 'List a folder on a phone, newest first'
complete -c freight -n "__fish_freight_needs_command" -f -a "pull" -d 'Copy files and folders from a phone to the Mac'
complete -c freight -n "__fish_freight_needs_command" -f -a "push" -d 'Copy files and folders from the Mac to a phone'
complete -c freight -n "__fish_freight_needs_command" -f -a "import" -d 'Copy photos and videos that haven\'t been imported yet'
complete -c freight -n "__fish_freight_needs_command" -f -a "pair" -d 'Add a phone over Wi-Fi'
complete -c freight -n "__fish_freight_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c freight -n "__fish_freight_using_subcommand devices" -l json -d 'Print one JSON object per line'
complete -c freight -n "__fish_freight_using_subcommand devices" -l wait -d 'Wait for the phone to be connected or unlocked'
complete -c freight -n "__fish_freight_using_subcommand devices" -s h -l help -d 'Print help'
complete -c freight -n "__fish_freight_using_subcommand ls" -l json -d 'Print one JSON object per line'
complete -c freight -n "__fish_freight_using_subcommand ls" -l wait -d 'Wait for the phone to be connected or unlocked'
complete -c freight -n "__fish_freight_using_subcommand ls" -s h -l help -d 'Print help'
complete -c freight -n "__fish_freight_using_subcommand pull" -l on-conflict -d 'What to do with a file whose name is taken at the target' -r -f -a "skip\t'Leave the file out'
replace\t'Replace the old file once the new one is complete. The old one is gone then'
keep-both\t'Keep the old file, and give the copy a number'"
complete -c freight -n "__fish_freight_using_subcommand pull" -l dry-run -d 'Only say what would happen, and change nothing'
complete -c freight -n "__fish_freight_using_subcommand pull" -l json -d 'Print one JSON object per line'
complete -c freight -n "__fish_freight_using_subcommand pull" -l wait -d 'Wait for the phone to be connected or unlocked'
complete -c freight -n "__fish_freight_using_subcommand pull" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c freight -n "__fish_freight_using_subcommand push" -l on-conflict -d 'What to do with a file whose name is taken at the target' -r -f -a "skip\t'Leave the file out'
replace\t'Replace the old file once the new one is complete. The old one is gone then'
keep-both\t'Keep the old file, and give the copy a number'"
complete -c freight -n "__fish_freight_using_subcommand push" -l dry-run -d 'Only say what would happen, and change nothing'
complete -c freight -n "__fish_freight_using_subcommand push" -l json -d 'Print one JSON object per line'
complete -c freight -n "__fish_freight_using_subcommand push" -l wait -d 'Wait for the phone to be connected or unlocked'
complete -c freight -n "__fish_freight_using_subcommand push" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c freight -n "__fish_freight_using_subcommand import" -l to -d 'The folder on the Mac to copy them into. It must exist' -r -f -a "(__fish_complete_directories)"
complete -c freight -n "__fish_freight_using_subcommand import" -l phone -d 'The phone to import from, by its name or ID. Needed if several are connected' -r -f
complete -c freight -n "__fish_freight_using_subcommand import" -l same-phone -d 'Whether this phone over Wi-Fi is the one that you used with a cable: yes, no, or its ID. The answer is remembered' -r -f
complete -c freight -n "__fish_freight_using_subcommand import" -l by-day -d 'Make one folder per day'
complete -c freight -n "__fish_freight_using_subcommand import" -l dry-run -d 'Only say what would be copied, and change nothing'
complete -c freight -n "__fish_freight_using_subcommand import" -l json -d 'Print one JSON object per line'
complete -c freight -n "__fish_freight_using_subcommand import" -l wait -d 'Wait for the phone to be connected or unlocked'
complete -c freight -n "__fish_freight_using_subcommand import" -s h -l help -d 'Print help'
complete -c freight -n "__fish_freight_using_subcommand pair" -l address -d 'Show an address to type instead of a code to scan'
complete -c freight -n "__fish_freight_using_subcommand pair" -s h -l help -d 'Print help'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "devices" -d 'List connected phones with their storages and free space'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "ls" -d 'List a folder on a phone, newest first'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "pull" -d 'Copy files and folders from a phone to the Mac'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "push" -d 'Copy files and folders from the Mac to a phone'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "import" -d 'Copy photos and videos that haven\'t been imported yet'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "pair" -d 'Add a phone over Wi-Fi'
complete -c freight -n "__fish_freight_using_subcommand help; and not __fish_seen_subcommand_from devices ls pull push import pair help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c freight -n "__fish_freight_using_subcommand devices ls import" -f
complete -c freight -n "__fish_freight_using_subcommand pull" -f -a "(__fish_complete_directories)"
