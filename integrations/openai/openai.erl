%% One non-streaming Responses request. Only typed outcomes cross into Hirð.
-module(openai).
-export([generate/1]).

-define(API, "https://api.openai.com/v1/responses").
-define(TIMEOUT, 60000).
-define(MAX_INT, 9223372036854775807).

generate(#{model := Model, prompt := Prompt, max_output_tokens := Limit, schema := Shape})
  when byte_size(Model) > 0, Limit >= 16, Limit =< ?MAX_INT ->
    case os:getenv("OPENAI_API_KEY", "") of
        "" -> failed(missing_api_key);
        Key ->
            Format = #{type => json_schema, name => <<"result">>, strict => true,
                       schema => schema(root(Shape))},
            Body = #{model => Model, input => Prompt, max_output_tokens => Limit,
                     store => false, text => #{format => Format}},
            case post(Key, iolist_to_binary(json:encode(Body))) of
                {ok, {{_, 200, _}, _, Data}} -> response(Data, Shape);
                {ok, {{_, Status, _}, _, _}} -> failed({http_error, Status});
                {error, Reason} ->
                    case timed_out(Reason) of
                        true -> failed(timeout);
                        false -> failed(transport_error)
                    end
            end
    end;
generate(_) -> failed(invalid_request).

failed(Reason) -> {generation_failed, Reason, none}.

timed_out({failed_connect, Reasons}) ->
    lists:any(fun({_, _, R}) -> timed_out(R); (_) -> false end, Reasons);
timed_out(timeout) -> true;
timed_out(etimedout) -> true;
timed_out(_) -> false.

%% Do not redirect the bearer token or let a Retry-After header repeat a paid call.
post(Key, Body) ->
    try
        {ok, _} = application:ensure_all_started(ssl),
        {ok, _} = application:ensure_all_started(inets),
        Options = [{ssl, httpc:ssl_verify_host_options(true)}, {autoredirect, false},
                   {autoretry, 0}, {timeout, ?TIMEOUT}],
        Headers = [{"authorization", "Bearer " ++ Key}],
        httpc:request(post, {?API, Headers, "application/json", Body},
                      Options, [{body_format, binary}])
    catch
        error:_ -> {error, unavailable};
        exit:_ -> {error, unavailable}
    end.

%% Structured Outputs requires an object at the root.
root({record, _} = Shape) -> Shape;
root(Shape) -> {record, [{value, Shape}]}.

schema(string) -> #{type => string};
schema(int) -> #{type => integer};
schema(bool) -> #{type => boolean};
schema({list, Item}) -> #{type => array, items => schema(Item)};
schema({record, Fields}) ->
    Props = [{atom_to_binary(K), schema(S)} || {K, S} <- Fields],
    #{type => object, properties => maps:from_list(Props),
      required => [K || {K, _} <- Props], additionalProperties => false}.

%% Reject duplicate keys and trailing data in both the envelope and the answer.
decode(Data) ->
    Finish = fun(Pairs, Acc) ->
        Map = maps:from_list(Pairs),
        true = map_size(Map) =:= length(Pairs),
        {Map, Acc}
    end,
    try json:decode(Data, ok, #{object_finish => Finish}) of
        {Value, ok, <<>>} -> Value;
        _ -> invalid
    catch error:_ -> invalid end.

response(Data, Shape) ->
    Envelope = decode(Data),
    Usage = usage(Envelope),
    try
        Value = answer(Envelope, Shape),
        case Usage of
            {some, Tokens} -> {generated, Value, Tokens};
            none -> failed(invalid_usage)
        end
    catch throw:Reason -> {generation_failed, Reason, Usage} end.

answer(#{<<"status">> := <<"incomplete">>}, _) -> throw(incomplete_response);
answer(#{<<"status">> := <<"failed">>}, _) -> throw(provider_error);
answer(#{<<"error">> := E}, _) when E =/= null -> throw(provider_error);
answer(#{<<"incomplete_details">> := D}, _) when D =/= null -> throw(incomplete_response);
answer(#{<<"status">> := <<"completed">>, <<"output">> := Items}, Shape) ->
    Value = checked(root(Shape), decode(final_text(Items))),
    case Shape of
        {record, _} -> Value;
        _ -> maps:get(value, Value)
    end;
answer(_, _) -> throw(malformed_response).

%% Ignore reasoning and intermediate commentary, never concatenate answers.
final_text([#{<<"type">> := <<"reasoning">>} | Rest]) -> final_text(Rest);
final_text([#{<<"type">> := <<"message">>, <<"phase">> := <<"commentary">>} | Rest]) ->
    final_text(Rest);
final_text([#{<<"type">> := <<"message">>, <<"role">> := <<"assistant">>,
              <<"status">> := <<"completed">>, <<"content">> := [Part]}]) ->
    case Part of
        #{<<"type">> := <<"refusal">>} -> throw(refused);
        #{<<"type">> := <<"output_text">>, <<"text">> := Text} when is_binary(Text) -> Text;
        _ -> throw(malformed_response)
    end;
final_text(_) -> throw(malformed_response).

%% Only compiler-supplied keys become atoms. Require exactly the declared fields.
checked(string, V) when is_binary(V) -> V;
checked(bool, V) when is_boolean(V) -> V;
checked(int, V) when is_integer(V), V >= -9223372036854775808, V =< ?MAX_INT -> V;
checked({list, S}, V) when is_list(V) -> [checked(S, E) || E <- V];
checked({record, Fields}, V) when map_size(V) =:= length(Fields) ->
    maps:from_list([{K, checked(S, maps:get(atom_to_binary(K), V, invalid))}
                    || {K, S} <- Fields]);
checked(_, _) -> throw(malformed_response).

%% Preserve a valid meter even if the answer is unusable.
usage(#{<<"usage">> :=
          #{<<"input_tokens">> := In, <<"output_tokens">> := Out, <<"total_tokens">> := Total,
            <<"input_tokens_details">> := #{<<"cached_tokens">> := Cached} = Details,
            <<"output_tokens_details">> := #{<<"reasoning_tokens">> := Reasoning}}})
  when is_integer(In), In >= 0, is_integer(Out), Out >= 0,
       Total =:= In + Out, Total =< ?MAX_INT,
       is_integer(Cached), Cached >= 0, Cached =< In,
       is_integer(Reasoning), Reasoning >= 0, Reasoning =< Out ->
    Usage = #{input_tokens => In, cached_tokens => Cached, output_tokens => Out,
              reasoning_tokens => Reasoning, total_tokens => Total},
    case maps:find(<<"cache_write_tokens">>, Details) of
        error -> {some, Usage#{cache_write_tokens => none}};
        {ok, N} when is_integer(N), N >= 0, N + Cached =< In ->
            {some, Usage#{cache_write_tokens => {some, N}}};
        _ -> none
    end;
usage(_) -> none.
