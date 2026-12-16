%% Offline stand-in for a model returning text and billed tokens.
-module(model).
-export([complete/1]).

complete(#{prompt := <<"Summarize the patch">>}) ->
    #{text => <<"Adds an audit log">>, tokens => 7};
complete(#{prompt := <<"Review: ", _/binary>>}) ->
    #{text => <<"Looks good">>, tokens => 3};
complete(_) ->
    throw({hird_exn, unavailable}).
