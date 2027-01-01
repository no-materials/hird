%% Project local v1 recordings to the fields needed for comparison. Never
%% forward provider prompts, generated content or unrelated tool payloads.
-module(evidence).
-export([read/1, print/1]).

read(#{}) ->
    try
        Records = lines(os:getenv("HIRD_RUN_LOG")),
        Events = lists:filtermap(fun event/1, Records),
        Ids = [Id || {_, {began, #{id := Id}}} <- Events],
        length(Ids) =:= length(lists:usort(Ids)) orelse throw(duplicate_run_id),
        ByProcess = maps:groups_from_list(fun({P, _}) -> P end, fun({_, E}) -> E end, Events),
        Reviews = case os:getenv("HIRD_REVIEWS") of
            false -> [];
            Path -> [review(R) || R <- lines(Path)]
        end,
        #{streams => [S || {_, S} <- lists:sort(maps:to_list(ByProcess))], reviews => Reviews}
    catch
        %% Foreign error terms can contain entire source records.
        throw:duplicate_run_id -> error(duplicate_run_id);
        error:_ -> error(invalid_run_evidence)
    end.

lines(Path) ->
    {ok, Data} = file:read_file(Path),
    [pricing:decode(L) || L <- binary:split(Data, <<"\n">>, [global]), L =/= <<>>].

event(#{<<"schema_version">> := 1, <<"caller">> := Caller, <<"tool">> := Tool,
        <<"args">> := Args, <<"result">> := Result}) ->
    case project(Tool, Args, Result) of
        skip -> false;
        Event ->
            %% Use the same stream identity as the BEAM replay cursor.
            [_, Process] = binary:split(Caller, <<"@">>),
            {true, {text(Process), Event}}
    end.

project(<<"BeginRun">>, Args, #{<<"ok">> := Id}) ->
    {began, #{id => text(Id), work => text(maps:get(<<"work">>, Args)),
              retry_of => option(maps:get(<<"retry_of">>, Args), fun text/1)}};
project(<<"EndRun">>, Args, #{<<"ok">> := null}) ->
    Succeeded = case maps:get(<<"succeeded">>, Args) of
        #{<<"ctor">> := <<"True">>, <<"args">> := []} -> true;
        #{<<"ctor">> := <<"False">>, <<"args">> := []} -> false
    end,
    {ended, #{id => text(maps:get(<<"id">>, Args)), succeeded => Succeeded,
              artifact => option(maps:get(<<"artifact">>, Args), fun text/1)}};
project(<<"ReadOpenaiPrices">>, _, #{<<"ok">> := Rates}) ->
    {prices, pricing:rates(Rates)};
project(<<"Generate">>, Args, #{<<"ok">> := Result}) ->
    {Error, Usage} = case Result of
        #{<<"ctor">> := <<"Generated">>, <<"args">> := [_, U]} ->
            {none, {some, usage(U)}};
        #{<<"ctor">> := <<"GenerationFailed">>, <<"args">> := [#{<<"ctor">> := Reason}, U]} ->
            {{some, text(Reason)}, option(U, fun usage/1)}
    end,
    {called, #{model => text(maps:get(<<"model">>, Args)), error => Error, usage => Usage}};
project(Name, _, _) when Name =/= <<"BeginRun">>, Name =/= <<"EndRun">>,
                         Name =/= <<"ReadOpenaiPrices">>, Name =/= <<"Generate">> -> skip.

usage(U) ->
    Input = count(maps:get(<<"input_tokens">>, U)),
    Cached = count(maps:get(<<"cached_tokens">>, U)),
    Writes = option(maps:get(<<"cache_write_tokens">>, U), fun count/1),
    Output = count(maps:get(<<"output_tokens">>, U)),
    Reasoning = count(maps:get(<<"reasoning_tokens">>, U)),
    Total = count(maps:get(<<"total_tokens">>, U)),
    true = Total =:= Input + Output andalso Reasoning =< Output,
    true = Cached + (case Writes of none -> 0; {some, N} -> N end) =< Input,
    #{input_tokens => Input, cached_tokens => Cached, cache_write_tokens => Writes,
      output_tokens => Output, reasoning_tokens => Reasoning, total_tokens => Total}.

option(#{<<"ctor">> := <<"None">>, <<"args">> := []}, _) -> none;
option(#{<<"ctor">> := <<"Some">>, <<"args">> := [V]}, F) -> {some, F(V)}.

review(#{<<"id">> := Id, <<"artifact">> := Ref} = R) ->
    Seconds = case maps:get(<<"reviewer_seconds">>, R, null) of
        null -> none;
        N -> {some, count(N)}
    end,
    Outcome = case maps:get(<<"outcome">>, R, null) of
        null -> none;
        #{<<"verdict">> := V, <<"evidence">> := E} ->
            {some, #{verdict => text(V), evidence => text(E)}}
    end,
    #{id => text(Id), artifact => text(Ref), reviewer_seconds => Seconds, outcome => Outcome}.

text(B) when byte_size(B) > 0 -> B.
count(N) when is_integer(N), N >= 0, N < (1 bsl 63) -> N.

print(#{attempts := Attempts}) ->
    lists:foreach(fun(A) -> ok = io:put_chars([json:encode(value(A)), $\n]) end, Attempts).

value(none) -> null;
value({some, V}) -> value(V);
value(#{known_usd_trillionths := N} = M) ->
    value((maps:remove(known_usd_trillionths, M))#{known_usd => usd(N)});
value(#{calculated_usd_trillionths := Amount} = M) ->
    value((maps:remove(calculated_usd_trillionths, M))#{calculated_usd => usd(Amount)});
value(M) when is_map(M) -> maps:map(fun(_, V) -> value(V) end, M);
value(L) when is_list(L) -> [value(V) || V <- L];
value(V) -> V.

%% Keep all twelve decimal places through JSON consumers that use floats.
usd(none) -> null;
usd({some, N}) ->
    Scale = 1000000000000,
    iolist_to_binary(io_lib:format("~B.~12..0B", [N div Scale, N rem Scale])).
