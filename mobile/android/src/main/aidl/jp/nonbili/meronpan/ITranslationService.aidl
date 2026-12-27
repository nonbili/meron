package jp.nonbili.meronpan;

// Copied from github.com/nonbili/meronpan. Only add methods at the
// end: the order is the wire format.
interface ITranslationService {
    /** Runs a request from companion/companion.go and returns its JSON reply. Blocks. */
    String call(String method, String payload);
}
