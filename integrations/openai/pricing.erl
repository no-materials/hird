-module(pricing).
-export([read/1, rates/1, decode/1]).

%% An unavailable or malformed price sheet must not prevent a run.
read(#{}) ->
    case file:read_file(os:getenv("HIRD_OPENAI_PRICES", "")) of
        {ok, Bytes} ->
            try rates(decode(Bytes))
            catch error:_ -> [] end;
        {error, _} -> []
    end.

%% Reject duplicate fields rather than silently choosing one of two prices.
decode(Bytes) ->
    Unique = fun(Pairs, Acc) ->
        Map = maps:from_list(Pairs),
        true = map_size(Map) =:= length(Pairs),
        {Map, Acc}
    end,
    {Value, ok, <<>>} = json:decode(Bytes, ok, #{object_finish => Unique}),
    Value.

%% Apply the same checks to the file and to the captured tool result.
rates(Items) when is_list(Items) ->
    Rates = [rate(R) || R <- Items],
    Models = [Model || #{model := Model} <- Rates],
    true = length(lists:usort(Models)) =:= length(Models),
    Rates.

rate(#{<<"model">> := Model, <<"source">> := Source, <<"version">> := Version,
       <<"usd_micros_per_million">> := Prices})
  when byte_size(Model) > 0, byte_size(Source) > 0, byte_size(Version) > 0 ->
    #{model => Model, source => Source, version => Version,
      usd_micros_per_million => #{input => price(Prices, <<"input">>),
                                  cached => price(Prices, <<"cached">>),
                                  cache_write => price(Prices, <<"cache_write">>),
                                  output => price(Prices, <<"output">>)}}.

price(Prices, Key) ->
    N = maps:get(Key, Prices),
    true = is_integer(N) andalso N >= 0 andalso N < (1 bsl 63),
    N.
