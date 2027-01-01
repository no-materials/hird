-module(runs).
-export([fresh_id/1]).

fresh_id(#{}) ->
    binary:encode_hex(crypto:strong_rand_bytes(16), lowercase).
